//! What messages about a native manifest or a clone list say where a TOML manifest's wording would
//! name tables, keys, or fields that the author did not write.

use batfiles_format::records::{self, Field, Kind, RecordType};
use batfiles_format::{Content, Document, FieldPath, Problem, ReadError, Step, dotted_key};

use super::assignment::ConfigPath;
use super::check::{ManifestErrorKind, named_remote_of, tree_of};
use super::data::{DATE_OR_TIME, NOT_FINITE, not_data};
use super::file::ManifestFormat;

impl ManifestErrorKind {
    /// The message for a manifest in `format`. Displaying the error gives the TOML one.
    pub fn message(&self, format: ManifestFormat) -> String {
        match format {
            ManifestFormat::Native => self.native().unwrap_or_else(|| self.to_string()),
            ManifestFormat::Toml => self.to_string(),
        }
    }

    /// The message for a native manifest, if the TOML one does not serve.
    fn native(&self) -> Option<String> {
        let shown = |path: &ConfigPath| path.written_in(ManifestFormat::Native);
        Some(match self {
            Self::SourceRemoteUndeclared { record, written } => format!(
                "{record}: source `{written}` names {}, which this manifest does not declare; {}",
                tree_of(written),
                add_remote(&named_remote_of(written).to_string())
            ),
            Self::InclusionRemoteUndeclared { record, remote } => format!(
                "{record}: remote `{remote}` is not declared by this manifest; {}",
                add_remote(remote.as_str())
            ),
            Self::AfterRemoteUndeclared { record, remote } => format!(
                "{record}: `after` names `@{remote}`, which this manifest does not declare; {}",
                add_remote(remote.as_str())
            ),
            Self::ForgeUndeclared { record, forge } => format!(
                "{record}: release names forge `{forge}`, which this manifest does not declare; \
                 add `{forge}: <origin> <api>` to `[forges]`"
            ),
            Self::NothingAssigned { record } => format!(
                "{record}: the block is empty; an `edit-config` action assigns at least one value, \
                 as `key = value`"
            ),
            Self::AssignmentSyntax {
                record,
                path,
                source,
                ..
            } => format!("{record}: `{}` {source}", shown(path)),
            Self::AssignmentRepeated { record, path } => {
                format!("{record}: assigns `{}` more than once", shown(path))
            }
            Self::AssignmentsOverlap {
                record,
                outer,
                inner,
            } => format!(
                "{record}: assigns both `{}` and `{}`, which is inside it",
                shown(outer),
                shown(inner)
            ),
            Self::EveryAndAfter { record } => {
                format!("{record}: a trigger is `trigger.every` or `trigger.after`, not both")
            }
            Self::StatefulTriggerWithoutId { record, trigger } => format!(
                "{record}: its `{trigger}` trigger records when the action last succeeded under \
                 the action's address, so the action needs an ID: start it with `<id>:`"
            ),
            Self::FieldBesideCases { record, field } => format!(
                "{record}: `{field}` cannot be written beside a block of cases: a variable either \
                 has cases, each with its own attributes, or is one declaration"
            ),
            Self::VariableUnsourced { record } => {
                format!("{record}: a variable needs a value, `command=`, or a block of cases")
            }
            Self::CasesEmpty { record } => {
                format!("{record}: the block is empty; write at least one case in it")
            }
            Self::FieldBesideValue { record, field } => format!(
                "{record}: `{field}` cannot be written beside a value: a case is a value or runs \
                 a `command`, and each takes only its own attributes"
            ),
            Self::CaseUnsourced { record } => {
                format!("{record}: a case needs a value or `command=`")
            }
            Self::ForgeCredentialsNotHttps { record, field } => format!(
                "{record}: {field} is not https://, and a forge with `credentials=git` sends them \
                 only over https://"
            ),
            Self::ForgeCredentialsElsewhere { record } => format!(
                "{record}: api is not on the origin's host and port, so a forge with \
                 `credentials=git` would send the origin's credential elsewhere; only \
                 https://github.com may name https://api.github.com"
            ),
            _ => return None,
        })
    }
}

/// How to declare the remote `id` that an action needs.
fn add_remote(id: &str) -> String {
    format!("add it to `[remotes]`, such as `{id}: git <url>`")
}

/// Why the native manifest or clone list `document` does not follow the schema, for `error` from reading it.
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
        Problem::Other if inside == ["trigger"] => {
            wrong_value(shape, &inside, false, found, "a trigger")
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
/// which the schema describes as `expected`. A record's value without a key has the keys `value`
/// or none.
fn wrong_value(
    shape: &RecordType,
    keys: &[&str],
    in_list: bool,
    found: Option<&Content>,
    expected: &str,
) -> String {
    if let [] | ["value"] = keys {
        return match shape.name == records::VARIABLE.name || shape.name == records::CASE.name {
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

/// Every way to write a trigger.
const TRIGGERS: &str = "`trigger=always`, `trigger=bootstrap`, `trigger=once`, \
     `trigger.every=<duration>`, `trigger.after=<id>`, or on a copy, template, edit-config, or \
     fetch action `trigger=missing`";

/// What the field `keys` of a `shape` record holds. `described` is how the schema says it,
/// which serves unless it speaks of TOML or says only that the value is text.
fn expected_in(shape: &RecordType, keys: &[&str], described: &str) -> String {
    let kind = match keys {
        [name] => shape.field(name).map(|field| field.kind),
        _ => None,
    };
    match keys {
        ["trigger"] => format!("one of {TRIGGERS}"),
        ["mode"] => "four octal digits, from `0000` through `0777`".to_owned(),
        ["release"] => "a repository as `OWNER/REPO`, or be written as attributes such as \
             `release.repo=OWNER/REPO`"
            .to_owned(),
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
