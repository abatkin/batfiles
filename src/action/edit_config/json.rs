//! JSON, and JSONC: JSON with comments and trailing commas.

use std::collections::BTreeMap;

use jsonc_parser::ast::{ObjectPropName, Value};
use jsonc_parser::common::Ranged as _;
use jsonc_parser::tokens::Token;
use jsonc_parser::{CollectOptions, CommentCollectionStrategy, ParseOptions, parse_to_ast};

use super::EditError;
use super::braces::{Notation, Shape, double_quoted, shape_replacing, unit_of};
use super::document::{
    Edits, Entry, Insertion, Kind, Layout, MAX_DEPTH, Node, Replacement, line_number, malformed,
};
use crate::manifest::assignment::ConfigFormat;
use crate::manifest::data::DataValue;

const SPACED: Notation = Notation {
    key: string,
    string,
    assign: ": ",
    comma: ", ",
    padding: "",
    line_comment: "//",
    block_comments: true,
    tall_objects: true,
    trailing_comma: false,
};

/// [`SPACED`] for a file written without spaces.
const COMPACT: Notation = Notation {
    assign: ":",
    comma: ",",
    ..SPACED
};

/// What a file with no indentation to follow is indented by.
const UNIT: &str = "  ";

fn string(text: &str) -> String {
    double_quoted(text, |character| {
        character
            .is_control()
            .then(|| format!("\\u{:04x}", u32::from(character)))
    })
}

/// A new file holding `entries`.
pub(super) fn create(entries: Vec<(String, DataValue)>) -> String {
    let entries: BTreeMap<_, _> = entries.into_iter().collect();
    let shape = Shape::Tall {
        indent: "",
        unit: UNIT,
        newline: "\n",
    };
    format!("{}\n", SPACED.value(&DataValue::Dictionary(entries), shape))
}

pub(super) fn edit(
    text: &str,
    root: &Node,
    replacements: &[Replacement<'_>],
    insertions: &[Insertion<'_>],
    edits: &mut Edits,
) -> Result<(), EditError> {
    let compact = match &root.kind {
        Kind::Map(entries) => entries
            .first()
            .is_some_and(|entry| text[entry.key_span.end..entry.value.span.start].ends_with(':')),
        _ => false,
    };
    let notation = if compact { &COMPACT } else { &SPACED };
    let unit = unit_of(text, root).unwrap_or(UNIT);
    let spread = root.is_empty_collection() || text[root.span.clone()].contains('\n');
    for Replacement { entry, value, .. } in replacements {
        let old = &entry.value;
        let shape = shape_replacing(text, entry.key_span.start, old, Some(unit), true);
        edits.replace(old.span.clone(), notation.value(value, shape));
    }
    for insertion in insertions {
        notation.insert(
            text,
            insertion.object,
            &insertion.entries,
            unit,
            spread,
            edits,
        );
    }
    Ok(())
}

/// Read a whole file of `format`, which is JSON or JSONC, strictly.
pub(super) fn parse(format: ConfigFormat, text: &str) -> Result<Node, EditError> {
    read(format, text).map_err(|error| match error {
        EditError::Malformed {
            format: ConfigFormat::Json,
            line,
            column,
            ..
        } => EditError::Malformed {
            format,
            line,
            column,
            comments: read(ConfigFormat::Jsonc, text).is_ok(),
        },
        error => error,
    })
}

fn read(format: ConfigFormat, text: &str) -> Result<Node, EditError> {
    let extended = format == ConfigFormat::Jsonc;
    let parsed = parse_to_ast(
        text,
        &CollectOptions {
            comments: CommentCollectionStrategy::AsTokens,
            tokens: true,
        },
        &ParseOptions {
            allow_comments: extended,
            allow_trailing_commas: extended,
            allow_loose_object_property_names: false,
            allow_missing_commas: false,
            allow_single_quoted_strings: false,
            allow_hexadecimal_numbers: false,
            allow_unary_plus_numbers: false,
            allow_bare_decimal_point_numbers: false,
            allow_non_finite_numbers: false,
            allow_extended_string_escapes: false,
        },
    )
    .map_err(|error| malformed(format, text, error.range().start))?;

    // The parser accepts control characters in strings, spaces that JSON does not have, and in an
    // empty object a comment even where none is allowed.
    let mut end = 0;
    for token in parsed.tokens.iter().flatten() {
        check_space(format, text, end, token.start())?;
        end = token.end();
        if let (Token::CommentLine(_) | Token::CommentBlock(_), false) = (&token.token, extended) {
            return Err(malformed(format, text, token.start()));
        }
        if let Token::String(_) = token.token
            && let Some(control) = text[token.start()..end].find(|c: char| c < ' ')
        {
            return Err(malformed(format, text, token.start() + control));
        }
    }
    check_space(format, text, end, text.len())?;

    let value = parsed
        .value
        .ok_or_else(|| malformed(format, text, text.len()))?;
    node(text, value, 0)
}

fn check_space(
    format: ConfigFormat,
    text: &str,
    start: usize,
    end: usize,
) -> Result<(), EditError> {
    match text[start..end].find(|c: char| !matches!(c, ' ' | '\t' | '\r' | '\n')) {
        Some(other) => Err(malformed(format, text, start + other)),
        None => Ok(()),
    }
}

fn node(text: &str, value: Value<'_>, depth: usize) -> Result<Node, EditError> {
    let range = value.range();
    if depth > MAX_DEPTH {
        return Err(EditError::Unsupported {
            what: "values nested too deeply",
            line: line_number(text, range.start),
        });
    }
    let kind = match value {
        Value::StringLit(literal) => Kind::Scalar(DataValue::String(literal.value.into_owned())),
        Value::BooleanLit(literal) => Kind::Scalar(DataValue::Boolean(literal.value)),
        Value::NumberLit(literal) => number(literal.value),
        Value::NullKeyword(_) => Kind::Opaque,
        Value::Array(array) => Kind::List(
            array
                .elements
                .into_iter()
                .map(|item| node(text, item, depth + 1))
                .collect::<Result<_, _>>()?,
        ),
        Value::Object(object) => Kind::Map(
            object
                .properties
                .into_iter()
                .map(|property| {
                    let key_span = property.name.start()..property.name.end();
                    let key = match property.name {
                        ObjectPropName::String(literal) => literal.value.into_owned(),
                        ObjectPropName::Word(word) => word.value.to_owned(),
                    };
                    Ok(Entry {
                        key,
                        key_span,
                        string_key: true,
                        value: node(text, property.value, depth + 1)?,
                    })
                })
                .collect::<Result<_, EditError>>()?,
        ),
    };
    Ok(Node {
        span: range.start..range.end,
        layout: Layout::Inline,
        kind,
    })
}

/// A number written with a point or an exponent is a float, and any other an integer.
fn number(written: &str) -> Kind {
    let value = match written.contains(['.', 'e', 'E']) {
        true => written
            .parse()
            .ok()
            .filter(|float: &f64| float.is_finite())
            .map(DataValue::Float),
        false => written.parse().ok().map(DataValue::Integer),
    };
    value.map_or(Kind::Opaque, Kind::Scalar)
}
