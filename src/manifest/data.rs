//! Literal structured data: a manifest's `[data]`, an `include-remote`'s `data`, and the
//! machine-local `data.toml`. See [data](../../docs/variables.md#data).

use std::collections::BTreeMap;
use std::fmt;

use batfiles_format::Document;
use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Unexpected, Visitor};
use serde::{Deserialize, Deserializer};
use simple_expressions::types::value::Value;
use simple_expressions::types::{dict, list};
use toml_datetime::de::VisitMap;

use super::diagnostic::{LoadError, ManifestLocation};

/// One value: a scalar, a list, or a dictionary, nested to any depth a document can write.
/// Floats are finite.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum DataValue {
    String(String),
    Boolean(bool),
    Integer(i64),
    Float(f64),
    List(Vec<Self>),
    Dictionary(BTreeMap<String, Self>),
}

impl DataValue {
    /// The value an expression reads. Collections become the evaluator's own lists and
    /// dictionaries, which its loops and collection methods accept.
    pub fn to_value(&self) -> Value {
        match self {
            Self::String(text) => Value::from(text.as_str()),
            Self::Boolean(boolean) => Value::from(*boolean),
            Self::Integer(integer) => Value::from(*integer),
            Self::Float(float) => Value::from(*float),
            Self::List(items) => list::new(items.iter().map(Self::to_value).collect()),
            Self::Dictionary(entries) => dict::new(
                entries
                    .iter()
                    .map(|(key, value)| (key.clone(), value.to_value()))
                    .collect(),
            ),
        }
    }
}

/// `key` on one line, whatever characters it holds.
fn shown(key: &str) -> impl fmt::Display {
    key.escape_debug()
}

/// A literal value on its own, such as an assignment's `value`. What it does not hold is refused
/// at any depth, naming the key or index that holds it and never the value.
impl<'de> Deserialize<'de> for DataValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        ValueAt {
            holder: "",
            path: "value".to_owned(),
        }
        .deserialize(deserializer)
    }
}

/// What TOML holds and data does not.
pub(super) const NOT_FINITE: &str = "NaN or an infinity";
pub(super) const DATE_OR_TIME: &str = "a date or time";

/// Why the value at `path` is refused: it holds `what`, which data does not.
pub(super) fn not_data(path: &str, what: &str) -> String {
    format!(
        "`{path}` holds {what}; data holds strings, booleans, integers, finite floats, arrays, \
         and tables"
    )
}

/// Reads the value at `path`, refusing one that data does not hold where it is written.
struct ValueAt {
    /// What a message calls the path, with a space after it, or nothing.
    holder: &'static str,
    path: String,
}

impl ValueAt {
    /// This value holds `what`, which data does not.
    fn refused<E: de::Error>(&self, what: &str) -> E {
        E::custom(format!("{}{}", self.holder, not_data(&self.path, what)))
    }

    /// The value inside this one that `step`, such as `[0]` or `.key`, leads to.
    fn within(&self, step: fmt::Arguments<'_>) -> Self {
        Self {
            holder: self.holder,
            path: format!("{}{step}", self.path),
        }
    }
}

impl<'de> DeserializeSeed<'de> for ValueAt {
    type Value = DataValue;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<DataValue, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for ValueAt {
    type Value = DataValue;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a string, boolean, 64-bit integer, float, array, or table")
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<DataValue, E> {
        Ok(DataValue::String(text.to_owned()))
    }

    fn visit_bool<E: de::Error>(self, boolean: bool) -> Result<DataValue, E> {
        Ok(DataValue::Boolean(boolean))
    }

    fn visit_i64<E: de::Error>(self, integer: i64) -> Result<DataValue, E> {
        Ok(DataValue::Integer(integer))
    }

    fn visit_f64<E: de::Error>(self, float: f64) -> Result<DataValue, E> {
        match float.is_finite() {
            true => Ok(DataValue::Float(float)),
            false => Err(self.refused(NOT_FINITE)),
        }
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<DataValue, A::Error> {
        let mut items = Vec::new();
        while let Some(item) =
            seq.next_element_seed(self.within(format_args!("[{}]", items.len())))?
        {
            items.push(item);
        }
        Ok(DataValue::List(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<DataValue, A::Error> {
        let entries = entries(map, |key| self.within(format_args!(".{}", shown(key))))?;
        entries
            .map(DataValue::Dictionary)
            .ok_or_else(|| self.refused(DATE_OR_TIME))
    }
}

/// The entries of a table, each read by the seed that `value_at` gives for its key. None if
/// `map` is a date or time, which TOML presents as a map that only its first key tells apart.
fn entries<'de, A: MapAccess<'de>>(
    mut map: A,
    value_at: impl Fn(&str) -> ValueAt,
) -> Result<Option<BTreeMap<String, DataValue>>, A::Error> {
    let mut entries = BTreeMap::new();
    let mut next = match VisitMap::next_key_seed(&mut map)? {
        None => None,
        Some(VisitMap::Key(key)) => Some(key.into_owned()),
        Some(VisitMap::Datetime(_)) => return Ok(None),
    };
    while let Some(key) = next {
        let value = map.next_value_seed(value_at(&key))?;
        entries.insert(key, value);
        next = map.next_key()?;
    }
    Ok(Some(entries))
}

/// Values by top-level key, exactly as one document or inclusion writes them.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct DataTable(BTreeMap<String, DataValue>);

impl DataTable {
    /// Read the text of a machine-local `data.toml`, locating in it whatever is refused.
    pub fn parse(text: &str) -> Result<Self, LoadError> {
        let document = Document::from_data_toml(text).map_err(|error| LoadError::Data {
            location: ManifestLocation::new(text, &error.span, error.first.as_ref()),
            message: error.message,
        })?;
        document.read().map_err(|error| LoadError::Data {
            location: ManifestLocation::new(text, &document.span(error.path(), error.part()), None),
            message: error.to_string(),
        })
    }

    /// Whether the top-level key `key` is written.
    pub fn contains(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }

    /// Each top-level key and the value an expression reads there.
    pub fn values(&self) -> impl Iterator<Item = (String, Value)> + '_ {
        self.0
            .iter()
            .map(|(key, value)| (key.clone(), value.to_value()))
    }
}

/// Dates, times, NaN, and infinities are refused at any depth, naming the key that holds them,
/// and so is anything but a table in place of the whole.
impl<'de> Deserialize<'de> for DataTable {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct TableVisitor;

        impl<'de> Visitor<'de> for TableVisitor {
            type Value = DataTable;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a table of data")
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<DataTable, A::Error> {
                let entries = entries(map, |key| ValueAt {
                    holder: "data key ",
                    path: shown(key).to_string(),
                })?;
                entries.map(DataTable).ok_or_else(|| {
                    de::Error::invalid_type(Unexpected::Other("a date or time"), &self)
                })
            }
        }

        deserializer.deserialize_map(TableVisitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(document: &str) -> Result<DataTable, toml::de::Error> {
        toml::from_str(document)
    }

    fn text(text: &str) -> DataValue {
        DataValue::String(text.to_owned())
    }

    fn dictionary<const N: usize>(entries: [(&str, DataValue); N]) -> DataValue {
        DataValue::Dictionary(
            entries
                .into_iter()
                .map(|(key, value)| (key.to_owned(), value))
                .collect(),
        )
    }

    #[test]
    fn every_supported_type_keeps_its_type_at_any_depth() {
        let table = parse(
            r#"
token = "${env.TOKEN}"
count = 9223372036854775807
ratio = 1.0
off = false
none = []
empty = {}

[[providers]]
name = "local"
models = ["model-a", 2, 0.5, true]
"#,
        )
        .expect("supported types");
        let DataValue::Dictionary(entries) = dictionary([
            ("token", text("${env.TOKEN}")),
            ("count", DataValue::Integer(i64::MAX)),
            ("ratio", DataValue::Float(1.0)),
            ("off", DataValue::Boolean(false)),
            ("none", DataValue::List(Vec::new())),
            ("empty", dictionary([])),
            (
                "providers",
                DataValue::List(vec![dictionary([
                    ("name", text("local")),
                    (
                        "models",
                        DataValue::List(vec![
                            text("model-a"),
                            DataValue::Integer(2),
                            DataValue::Float(0.5),
                            DataValue::Boolean(true),
                        ]),
                    ),
                ])]),
            ),
        ]) else {
            unreachable!("a dictionary");
        };
        assert_eq!(table, DataTable(entries));
    }

    #[test]
    fn an_unsupported_value_is_refused_by_the_path_that_holds_it() {
        for (document, path, what) in [
            ("since = 2026-01-01", "since", "a date or time"),
            ("at = 07:30:00", "at", "a date or time"),
            ("a = [1, 2026-01-01T00:00:00Z]", "a[1]", "a date or time"),
            ("a.b = [{ c = nan }]", "a.b[0].c", "NaN or an infinity"),
            ("a = [[inf]]", "a[0][0]", "NaN or an infinity"),
            ("a = -inf", "a", "NaN or an infinity"),
        ] {
            let error = parse(document).expect_err(document).to_string();
            assert!(
                error.contains(&format!("data key `{path}` holds {what}")),
                "{document}: {error}"
            );
        }
    }

    #[test]
    fn a_refused_key_stays_on_one_line() {
        let error = parse("\"a\\nb\" = nan")
            .expect_err("not finite")
            .to_string();
        assert!(error.contains(r"data key `a\nb` holds"), "{error}");
    }

    #[test]
    fn a_refusal_is_located_at_the_value_itself() {
        let error = parse("ok = 1\nbad = [nan]\n").expect_err("not finite");
        let span = error.span().expect("a location");
        assert_eq!(&"ok = 1\nbad = [nan]\n"[span], "nan");
    }

    #[test]
    fn an_integer_outside_64_bits_is_refused() {
        assert!(parse("n = 9223372036854775808").is_err());
    }
}
