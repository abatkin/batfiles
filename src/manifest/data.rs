//! Literal structured data: a manifest's `[data]`, an `include-remote`'s `data`, and the
//! machine-local `data.toml`. See [data](../../docs/variables.md#data).

use std::collections::BTreeMap;
use std::fmt;

use serde::de::{self, DeserializeSeed, MapAccess, Unexpected, Visitor};
use serde::{Deserialize, Deserializer};
use simple_expressions::types::value::Value;
use simple_expressions::types::{dict, list};
use toml_datetime::de::VisitMap;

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

    /// Convert a TOML value written at `path`, refusing what data does not hold. `path` completes
    /// "... holds".
    fn from_toml(value: toml::Value, path: &str) -> Result<Self, Unsupported> {
        let unsupported = |what| Unsupported {
            path: path.to_owned(),
            what,
        };
        Ok(match value {
            toml::Value::String(text) => Self::String(text),
            toml::Value::Boolean(boolean) => Self::Boolean(boolean),
            toml::Value::Integer(integer) => Self::Integer(integer),
            toml::Value::Float(float) if float.is_finite() => Self::Float(float),
            toml::Value::Float(_) => return Err(unsupported("NaN or an infinity")),
            toml::Value::Datetime(_) => return Err(unsupported("a date or time")),
            toml::Value::Array(items) => Self::List(
                items
                    .into_iter()
                    .enumerate()
                    .map(|(index, item)| Self::from_toml(item, &format!("{path}[{index}]")))
                    .collect::<Result<_, _>>()?,
            ),
            toml::Value::Table(entries) => Self::Dictionary(
                entries
                    .into_iter()
                    .map(|(key, value)| {
                        let value = Self::from_toml(value, &format!("{path}.{}", shown(&key)))?;
                        Ok((key, value))
                    })
                    .collect::<Result<_, _>>()?,
            ),
        })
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
        let value = toml::Value::deserialize(deserializer)?;
        Self::from_toml(value, "value").map_err(|unsupported| {
            de::Error::custom(format!(
                "`{}` holds {}; {ACCEPTED}",
                unsupported.path, unsupported.what
            ))
        })
    }
}

/// What a value may be.
const ACCEPTED: &str = "data holds strings, booleans, integers, finite floats, arrays, and tables";

/// A TOML value that data does not hold, and where in the data it is. The value is not kept.
#[derive(Debug, thiserror::Error)]
#[error("data key `{path}` holds {what}; {ACCEPTED}")]
struct Unsupported {
    path: String,
    what: &'static str,
}

/// Values by top-level key, exactly as one document or inclusion writes them.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct DataTable(BTreeMap<String, DataValue>);

impl DataTable {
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
/// and so is anything but a table in place of the whole. An error names types and keys, never a
/// value.
impl<'de> Deserialize<'de> for DataTable {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct TableVisitor;

        impl<'de> Visitor<'de> for TableVisitor {
            type Value = DataTable;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a table of data")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<DataTable, A::Error> {
                // TOML presents a date or time as a map too, which only its first key tells apart.
                let mut next = match VisitMap::next_key_seed(&mut map)? {
                    None => None,
                    Some(VisitMap::Key(key)) => Some(key.into_owned()),
                    Some(VisitMap::Datetime(_)) => {
                        return Err(self.not_a_table("a date or time"));
                    }
                };
                let mut entries = BTreeMap::new();
                while let Some(key) = next {
                    let value = map.next_value_seed(ValueAt(&key))?;
                    entries.insert(key, value);
                    next = map.next_key()?;
                }
                Ok(DataTable(entries))
            }

            // The default for each of these quotes the value.
            fn visit_str<E: de::Error>(self, _: &str) -> Result<DataTable, E> {
                Err(self.not_a_table("a string"))
            }

            fn visit_bool<E: de::Error>(self, _: bool) -> Result<DataTable, E> {
                Err(self.not_a_table("a boolean"))
            }

            fn visit_i64<E: de::Error>(self, _: i64) -> Result<DataTable, E> {
                Err(self.not_a_table("an integer"))
            }

            fn visit_f64<E: de::Error>(self, _: f64) -> Result<DataTable, E> {
                Err(self.not_a_table("a float"))
            }
        }

        impl TableVisitor {
            fn not_a_table<E: de::Error>(&self, what: &str) -> E {
                E::invalid_type(Unexpected::Other(what), self)
            }
        }

        // Asking for a map would let a buffered value report itself, quoted.
        deserializer.deserialize_any(TableVisitor)
    }
}

/// Reads the value under a top-level key, so that a refusal is located at that value.
struct ValueAt<'a>(&'a str);

impl<'de> DeserializeSeed<'de> for ValueAt<'_> {
    type Value = DataValue;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<DataValue, D::Error> {
        let value = toml::Value::deserialize(deserializer)?;
        DataValue::from_toml(value, &shown(self.0).to_string()).map_err(de::Error::custom)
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
    fn a_refusal_is_located_at_the_top_level_key_that_holds_it() {
        let error = parse("ok = 1\nbad = [nan]\n").expect_err("not finite");
        let span = error.span().expect("a location");
        assert_eq!(&"ok = 1\nbad = [nan]\n"[span], "[nan]");
    }

    #[test]
    fn an_integer_outside_64_bits_is_refused() {
        assert!(parse("n = 9223372036854775808").is_err());
    }
}
