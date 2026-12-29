//! Build a caller's types from a document through serde, noting the path to whatever is refused.

use std::fmt;
use std::marker::PhantomData;

use serde::de::value::BorrowedStrDeserializer;
use serde::de::{
    self, DeserializeSeed, Deserializer, EnumAccess, Error as _, Expected, MapAccess, SeqAccess,
    Unexpected, VariantAccess, Visitor,
};
use serde::{Deserialize, forward_to_deserialize_any};
use toml_datetime::de::DatetimeDeserializer;

use crate::document::{Content, Entry, Table, Value};
use crate::path::{FieldPath, Part, Step};

/// The field that says which variant of an enum a table is.
const TAG: &str = "type";

/// Why a document is not the type its caller asked for. Displays as its message alone, which
/// speaks of tables and of fields as TOML has them; [`Problem`] is for a caller that says it
/// otherwise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadError {
    message: String,
    problem: Problem,
    path: FieldPath,
    part: Part,
}

/// What kind of refusal a [`ReadError`] is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// The record at the end of the path has no such field, but these. The path goes on to the
    /// field.
    UnknownField(&'static [&'static str]),
    /// The record at the end of the path lacks this field.
    MissingField(&'static str),
    /// The value at the end of the path is not what the field holds, which is this.
    WrongValue(String),
    /// Anything else, which only the message says.
    Other,
}

impl ReadError {
    fn of(problem: Problem, message: String) -> Self {
        Self {
            message,
            problem,
            path: FieldPath::default(),
            part: Part::Value,
        }
    }

    pub fn problem(&self) -> &Problem {
        &self.problem
    }

    /// The field or list item refused, or the record that lacks a field.
    pub fn path(&self) -> &FieldPath {
        &self.path
    }

    /// Whether the field's key is what was refused, or its value.
    pub fn part(&self) -> Part {
        self.part
    }

    fn within(mut self, step: Step) -> Self {
        self.path.enter(step);
        self
    }

    fn at_key(mut self, key: &str) -> Self {
        self.part = Part::Key;
        self.within(Step::Key(key.to_owned()))
    }
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ReadError {}

impl de::Error for ReadError {
    fn custom<T: fmt::Display>(message: T) -> Self {
        Self::of(Problem::Other, message.to_string())
    }

    fn invalid_type(found: Unexpected<'_>, expected: &dyn Expected) -> Self {
        Self::of(
            Problem::WrongValue(expected.to_string()),
            format!("invalid type: {found}, expected {expected}"),
        )
    }

    fn invalid_value(found: Unexpected<'_>, expected: &dyn Expected) -> Self {
        Self::of(
            Problem::WrongValue(expected.to_string()),
            format!("invalid value: {found}, expected {expected}"),
        )
    }

    fn unknown_variant(found: &str, expected: &'static [&'static str]) -> Self {
        let variants = OneOf(expected).to_string();
        let message = match expected {
            [] => format!("unknown variant `{found}`, there are no variants"),
            _ => format!("unknown variant `{found}`, expected {variants}"),
        };
        Self::of(Problem::WrongValue(variants), message)
    }

    fn unknown_field(field: &str, expected: &'static [&'static str]) -> Self {
        let fields = OneOf(expected);
        let message = match expected {
            [] => format!("unknown field `{field}`, there are no fields"),
            _ => format!("unknown field `{field}`, expected {fields}"),
        };
        Self::of(Problem::UnknownField(expected), message)
    }

    fn missing_field(field: &'static str) -> Self {
        Self::of(
            Problem::MissingField(field),
            format!("missing field `{field}`"),
        )
    }
}

/// Names as serde's own messages list them.
struct OneOf(&'static [&'static str]);

impl fmt::Display for OneOf {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<String> = self.0.iter().map(|name| format!("`{name}`")).collect();
        match names.as_slice() {
            [one, other] => write!(f, "{one} or {other}"),
            [only] => f.write_str(only),
            names => write!(f, "one of {}", names.join(", ")),
        }
    }
}

pub(crate) fn from_table<'de, T: Deserialize<'de>>(table: &'de Table) -> Result<T, ReadError> {
    T::deserialize(TableReader {
        table,
        tagged: false,
    })
}

/// Read `value`, reached by `step`, as `seed` asks.
fn read_value<'de, S: DeserializeSeed<'de>>(
    seed: S,
    value: &'de Value,
    step: Step,
) -> Result<S::Value, ReadError> {
    seed.deserialize(ValueReader(value))
        .map_err(|error| error.within(step))
}

#[derive(Clone, Copy)]
struct ValueReader<'de>(&'de Value);

impl<'de> Deserializer<'de> for ValueReader<'de> {
    type Error = ReadError;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ReadError> {
        match &self.0.content {
            Content::String(text) => visitor.visit_borrowed_str(text),
            Content::Integer(integer) => visitor.visit_i64(*integer),
            Content::Float(float) => visitor.visit_f64(*float),
            Content::Boolean(boolean) => visitor.visit_bool(*boolean),
            Content::Datetime(datetime) => visitor.visit_map(DatetimeDeserializer::new(*datetime)),
            Content::List(list) => visitor.visit_seq(Items {
                items: list.items.iter().enumerate(),
            }),
            Content::Table(_) | Content::Data(_) => match self.0.content.as_table() {
                Some(table) => visitor.visit_map(Fields::of(table, false)),
                None => visitor.visit_unit(),
            },
        }
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ReadError> {
        visitor.visit_some(self)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value, ReadError> {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _name: &'static str,
        variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, ReadError> {
        match &self.0.content {
            Content::String(text) => visitor.visit_enum(Named(text)),
            Content::Table(table) => visitor.visit_enum(Tagged { table, variants }),
            _ => Err(ReadError::of(
                Problem::WrongValue("a string".to_owned()),
                "wanted string or table".to_owned(),
            )),
        }
    }

    forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf unit
        unit_struct seq tuple tuple_struct map struct identifier ignored_any
    }
}

/// The fields of a table, without the one that says which variant it is if that is `tagged`.
#[derive(Clone, Copy)]
struct TableReader<'de> {
    table: &'de Table,
    tagged: bool,
}

impl<'de> Deserializer<'de> for TableReader<'de> {
    type Error = ReadError;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ReadError> {
        visitor.visit_map(Fields::of(self.table, self.tagged))
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _name: &'static str,
        variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, ReadError> {
        visitor.visit_enum(Tagged {
            table: self.table,
            variants,
        })
    }

    forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf option
        unit unit_struct newtype_struct seq tuple tuple_struct map struct identifier ignored_any
    }
}

struct Items<'de> {
    items: std::iter::Enumerate<std::slice::Iter<'de, Value>>,
}

impl<'de> SeqAccess<'de> for Items<'de> {
    type Error = ReadError;

    fn next_element_seed<T: DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, ReadError> {
        self.items
            .next()
            .map(|(index, item)| read_value(seed, item, Step::Index(index)))
            .transpose()
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.items.len())
    }
}

struct Fields<'de> {
    entries: std::slice::Iter<'de, Entry>,
    tagged: bool,
    /// The entry whose key was read and whose value was not.
    current: Option<&'de Entry>,
}

impl<'de> Fields<'de> {
    fn of(table: &'de Table, tagged: bool) -> Self {
        Self {
            entries: table.entries.iter(),
            tagged,
            current: None,
        }
    }
}

impl<'de> MapAccess<'de> for Fields<'de> {
    type Error = ReadError;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, ReadError> {
        let tagged = self.tagged;
        self.current = self.entries.find(|entry| !(tagged && entry.key == TAG));
        self.current
            .map(|entry| {
                seed.deserialize(BorrowedStrDeserializer::new(&entry.key))
                    .map_err(|error: ReadError| error.at_key(&entry.key))
            })
            .transpose()
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value, ReadError> {
        let entry = self
            .current
            .take()
            .ok_or_else(|| de::Error::custom("a value was read before its key"))?;
        read_value(seed, &entry.value, Step::Key(entry.key.clone()))
    }
}

/// A string read as an enum, which can only be a variant with no content.
struct Named<'de>(&'de str);

impl Named<'_> {
    fn refused(&self) -> ReadError {
        let expected = format!("a table with a `{TAG}` field");
        de::Error::invalid_type(Unexpected::Str(self.0), &expected.as_str())
    }
}

impl<'de> EnumAccess<'de> for Named<'de> {
    type Error = ReadError;
    type Variant = Self;

    fn variant_seed<V: DeserializeSeed<'de>>(self, seed: V) -> Result<(V::Value, Self), ReadError> {
        Ok((
            seed.deserialize(BorrowedStrDeserializer::new(self.0))?,
            self,
        ))
    }
}

impl<'de> VariantAccess<'de> for Named<'de> {
    type Error = ReadError;

    fn unit_variant(self) -> Result<(), ReadError> {
        Ok(())
    }

    fn newtype_variant_seed<T: DeserializeSeed<'de>>(self, _: T) -> Result<T::Value, ReadError> {
        Err(self.refused())
    }

    fn tuple_variant<V: Visitor<'de>>(self, _: usize, _: V) -> Result<V::Value, ReadError> {
        Err(self.refused())
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        _: &'static [&'static str],
        _: V,
    ) -> Result<V::Value, ReadError> {
        Err(self.refused())
    }
}

/// A table read as an enum, which its `type` field selects a variant of.
struct Tagged<'de> {
    table: &'de Table,
    variants: &'static [&'static str],
}

impl<'de> Tagged<'de> {
    fn selected(&self) -> Result<String, ReadError> {
        let tag = self
            .table
            .get(TAG)
            .ok_or_else(|| ReadError::missing_field(TAG))?;
        let step = Step::Key(TAG.to_owned());
        let name = read_value(PhantomData::<String>, tag, step.clone())?;
        if self.variants.contains(&name.as_str()) {
            Ok(name)
        } else {
            Err(ReadError::unknown_variant(&name, self.variants).within(step))
        }
    }
}

impl<'de> EnumAccess<'de> for Tagged<'de> {
    type Error = ReadError;
    type Variant = TaggedContent<'de>;

    fn variant_seed<V: DeserializeSeed<'de>>(
        self,
        seed: V,
    ) -> Result<(V::Value, TaggedContent<'de>), ReadError> {
        // Only the content asked for tells an enum of records from one of plain names, which has
        // no use for a `type`. So a bad `type` waits, and any variant stands in for it.
        let variant = self.selected();
        let name = match &variant {
            Ok(name) => name,
            Err(_) => self.variants.first().copied().unwrap_or_default(),
        };
        let read = seed.deserialize(de::value::StrDeserializer::new(name))?;
        let content = TaggedContent {
            table: self.table,
            refused: variant.err(),
        };
        Ok((read, content))
    }
}

/// The fields of a [`Tagged`] table beside its `type`.
struct TaggedContent<'de> {
    table: &'de Table,
    /// What is wrong with the `type`.
    refused: Option<ReadError>,
}

impl<'de> TaggedContent<'de> {
    fn fields(self) -> Result<TableReader<'de>, ReadError> {
        match self.refused {
            Some(error) => Err(error),
            None => Ok(TableReader {
                table: self.table,
                tagged: true,
            }),
        }
    }
}

impl<'de> VariantAccess<'de> for TaggedContent<'de> {
    type Error = ReadError;

    /// Refused: a variant with no content is written as a string.
    fn unit_variant(self) -> Result<(), ReadError> {
        Err(de::Error::invalid_type(Unexpected::Map, &"a string"))
    }

    fn newtype_variant_seed<T: DeserializeSeed<'de>>(self, seed: T) -> Result<T::Value, ReadError> {
        seed.deserialize(self.fields()?)
    }

    fn tuple_variant<V: Visitor<'de>>(
        self,
        _len: usize,
        visitor: V,
    ) -> Result<V::Value, ReadError> {
        self.fields()?.deserialize_any(visitor)
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        _fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, ReadError> {
        self.fields()?.deserialize_any(visitor)
    }
}
