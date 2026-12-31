//! Say why a manifest or a clone list does not follow the schema in terms of what its author wrote:
//! records, attributes, and values without a key, and not the tables they are read as.

use batfiles_format::records::{self, Field, Kind, RecordType};
use batfiles_format::{Content, Document, FieldPath, Problem, ReadError, Step, dotted_key};

use super::data::{DATE_OR_TIME, NOT_FINITE, not_data};

/// Why the manifest or clone list `document` does not follow the schema, for `error` from reading it.
pub(super) fn schema_message(document: &Document, error: &ReadError) -> String {
    let steps = error.path().steps();
    let Some((depth, shape)) = records::record_at(document, error.path()) else {
        return error.to_string();
    };
    let inside: Vec<&str> = steps[depth..]
        .iter()
        .filter_map(|step| match step {
            Step::Key(key) => Some(key.as_str()),
            Step::Index(_) => None,
        })
        .collect();
    let found = document.get(error.path()).map(|value| &value.content);
    match error.problem() {
        Problem::UnknownField(_) => unknown_attribute(shape, &inside),
        Problem::MissingField(field) => {
            let key = inside.iter().chain([field]).copied().collect::<Vec<_>>();
            format!("`{}` is missing", dotted_key(&key))
        }
        Problem::WrongValue(expected) => {
            let in_list = steps.len() > depth && matches!(steps.last(), Some(Step::Index(_)));
            wrong_value(shape, &inside, in_list, found, expected)
        }
        Problem::Other => {
            literal_message(document, steps, found).unwrap_or_else(|| error.to_string())
        }
    }
}

/// Why `found`, at `steps`, cannot be in the value that an `edit-config` action assigns, naming
/// it from the key the author wrote. None if it is elsewhere or is not what data refuses.
fn literal_message(document: &Document, steps: &[Step], found: Option<&Content>) -> Option<String> {
    let what = match found? {
        Content::Float(_) => NOT_FINITE,
        Content::Datetime(_) => DATE_OR_TIME,
        _ => return None,
    };
    let [_, _, Step::Key(values), _, Step::Key(value), inside @ ..] = steps else {
        return None;
    };
    if (values.as_str(), value.as_str()) != ("values", "value") {
        return None;
    }
    let path = FieldPath::from(steps[..4].to_vec()).key("path");
    let keys: Vec<&str> = document
        .get(&path)?
        .content
        .as_list()?
        .items
        .iter()
        .filter_map(|key| match &key.content {
            Content::String(key) => Some(key.as_str()),
            _ => None,
        })
        .collect();
    let mut written = dotted_key(&keys);
    for step in inside {
        match step {
            Step::Key(key) => {
                written.push('.');
                written.push_str(&dotted_key(&[key]));
            }
            Step::Index(index) => written.push_str(&format!("[{index}]")),
        }
    }
    Some(not_data(&written, what))
}

/// Why `found` cannot be the attribute `keys` of a `shape` record, or an item `in_list` there,
/// which the schema describes as `expected`. A record's value without a key has the key `value`,
/// `id`, or none.
fn wrong_value(
    shape: &RecordType,
    keys: &[&str],
    in_list: bool,
    found: Option<&Content>,
    expected: &str,
) -> String {
    if let [] | ["value" | "id"] = keys {
        return match shape.takes_command() {
            true => format!("{} holds one string; a list goes in `[data]`", shape.name),
            false => format!("`{}` takes one address", shape.name),
        };
    }
    let key = dotted_key(keys);
    let must = match in_list {
        true => format!("an item of `{key}` must be {expected}"),
        false => format!("`{key}` must be {}", expected_in(shape, keys, expected)),
    };
    match found {
        Some(Content::Table(_) | Content::Data(_)) => {
            format!("{must}, and has no parts after a dot")
        }
        Some(found) => format!("{must}, not {}", described(found)),
        None => must,
    }
}

/// What the field `keys` of a `shape` record holds. `described` is how the schema says it,
/// which serves unless it says only what type the value is.
fn expected_in(shape: &RecordType, keys: &[&str], described: &str) -> String {
    let kind = match keys {
        [name] => shape.field(name).map(|field| field.kind),
        _ => None,
    };
    match keys {
        // One that batfiles evaluates is not in the repository.
        ["source"] if kind == Some(Kind::Template) => match shape.name {
            "git-clone" => "the URL or path of one Git repository".to_owned(),
            _ => "one URL".to_owned(),
        },
        ["repository"] => "the URL or path of one Git repository".to_owned(),
        _ if kind == Some(Kind::RepositoryPath) => "a repository path or `@remote/path`".to_owned(),
        [name] if matches!(kind, Some(Kind::Templates | Kind::Data)) => {
            format!("written an entry at a time, as `{name}.<name>=<value>`")
        }
        _ if kind == Some(Kind::Boolean) => "`true` or `false`".to_owned(),
        _ if described == "a sequence" => "a list".to_owned(),
        _ => described.to_owned(),
    }
}

/// A value as a message says what was written.
fn described(content: &Content) -> String {
    match content {
        Content::String(text) => format!("`{}`", text.escape_debug()),
        Content::Integer(integer) => format!("the number `{integer}`"),
        Content::Float(float) => format!("the number `{float}`"),
        Content::Boolean(boolean) => format!("`{boolean}`"),
        Content::Datetime(datetime) => format!("the date or time `{datetime}`"),
        Content::List(_) => "a list".to_owned(),
        Content::Table(_) | Content::Data(_) => "several values".to_owned(),
    }
}

/// What is wrong with the attribute `keys`, which a `shape` record does not take.
fn unknown_attribute(shape: &RecordType, keys: &[&str]) -> String {
    let written = dotted_key(keys);
    let (outer, inner): (_, Vec<&Field>) = match keys {
        [_] | [] => (shape.name, shape.attributes().collect()),
        [first, ..] => (
            *first,
            shape
                .attributes()
                .filter(|field| field.name == *first)
                .flat_map(|field| field.fields)
                .collect(),
        ),
    };
    let prefix = match keys.len() {
        0 | 1 => String::new(),
        _ => format!("{outer}."),
    };
    let names: Vec<String> = inner
        .iter()
        .map(|field| format!("`{prefix}{}`", field.name))
        .collect();
    let taker = match shape.writes_type() {
        true => format!("`{}`", shape.name),
        false => shape.name.to_owned(),
    };
    format!(
        "unknown attribute `{written}`: {taker} takes {}",
        names.join(", ")
    )
}
