//! What each record of a native manifest or a clone list is written with: its required fields in
//! the order they are written, and how the value of each field is read.
//!
//! The types of the `batfiles` package decide which records are valid. Tests there hold these
//! descriptions to those types.

use crate::document::{Content, Document, Value};
use crate::path::{FieldPath, Step};

/// The section that holds plain TOML, which a document keeps as text.
pub(crate) const DATA: &str = "data";

/// Every section of a manifest.
pub const SECTIONS: [&str; 6] = [
    "remotes",
    "forges",
    "actions",
    "vars",
    DATA,
    "default-disabled",
];

/// The section that holds the entries of a clone list, which writes no header for it.
pub const ENTRIES: &str = "entries";

/// What a record is written with. A position is permanent: a field added later is an attribute.
#[derive(Debug, Clone, Copy)]
pub struct RecordType {
    kind: RecordKind,
    /// The type as a record writes it, or what an error calls a record that writes none.
    pub name: &'static str,
    /// The fields written as values without a key, in order. All are required, except that a
    /// variable or a case can have a `command` instead.
    pub positional: &'static [Field],
    attributes: &'static [&'static [Field]],
    /// The field written as a block of lines between braces, if any.
    pub block: Option<&'static str>,
}

/// What a record is. The first two start with their type, after any label, and any other with its
/// first value, since where it is says what it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecordKind {
    /// An action or a remote.
    Typed,
    /// One that `[default-disabled]` lists.
    Candidate,
    Forge,
    Variable,
    /// One of the cases of a variable.
    Case,
    /// An entry of a clone list.
    CloneList,
}

impl RecordType {
    /// Whether this is an entry of a clone list, whose every field takes one value.
    pub(crate) fn is_clone_list_entry(&self) -> bool {
        self.kind == RecordKind::CloneList
    }

    /// Whether a record like this writes `name` as its type. For any other, `name` is only what an
    /// error calls it.
    pub fn writes_type(&self) -> bool {
        matches!(self.kind, RecordKind::Typed | RecordKind::Candidate)
    }

    /// Whether this is what `[default-disabled]` lists. One with only an `id` is that string.
    pub(crate) fn is_candidate(&self) -> bool {
        self.kind == RecordKind::Candidate
    }

    /// Whether this is a variable. One with only a value is that string, and not a table.
    pub fn is_variable(&self) -> bool {
        self.kind == RecordKind::Variable
    }

    /// Whether this is one of the cases of a variable.
    pub(crate) fn is_case(&self) -> bool {
        self.kind == RecordKind::Case
    }

    /// Whether a record like this can have a `command` in place of its value.
    pub fn takes_command(&self) -> bool {
        self.is_variable() || self.is_case()
    }

    /// The fields written as `key=value`, in any order.
    pub fn attributes(&self) -> impl Iterator<Item = &'static Field> {
        self.attributes.iter().copied().flatten()
    }

    /// The field `name`, whether it has a position or is an attribute.
    pub fn field(&self, name: &str) -> Option<&'static Field> {
        let mut fields = self.positional.iter().chain(self.attributes());
        fields.find(|field| field.name == name)
    }
}

/// Which of `types` describes `record`, going by its `type`.
pub(crate) fn typed(types: &'static [RecordType], record: &Value) -> Option<&'static RecordType> {
    match &record.content.as_table()?.get("type")?.content {
        Content::String(name) => types.iter().find(|shape| shape.name == name),
        _ => None,
    }
}

/// The record of `document` that `path` is in or leads to, as the number of its steps that lead
/// there, and what the record is written with. None outside any record, in `[data]`, and in a
/// record whose type is missing or unknown.
pub fn record_at(document: &Document, path: &FieldPath) -> Option<(usize, &'static RecordType)> {
    let steps = path.steps();
    let typed = |types| {
        let record = FieldPath::from(steps.get(..2)?.to_vec());
        typed(types, document.get(&record)?)
    };
    let (Step::Key(section), Some(second)) = (steps.first()?, steps.get(1)) else {
        return None;
    };
    match (section.as_str(), second) {
        ("actions", _) => Some((2, typed(ACTIONS)?)),
        ("remotes", _) => Some((2, typed(REMOTES)?)),
        ("forges", _) => Some((2, &FORGE)),
        (ENTRIES, _) => Some((2, &ENTRY)),
        ("vars", _) => match steps.get(2..4) {
            Some([Step::Key(cases), Step::Index(_)]) if VARIABLE.block == Some(cases) => {
                Some((4, &CASE))
            }
            _ => Some((2, &VARIABLE)),
        },
        ("default-disabled", Step::Key(list)) if steps.len() > 2 => {
            let (_, shape) = CANDIDATES.iter().find(|(name, _)| name == list)?;
            Some((3, shape))
        }
        _ => None,
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Field {
    pub name: &'static str,
    /// How the field's own value is read.
    pub kind: Kind,
    /// If the field may be a table, the fields written after its name and a dot.
    pub fields: &'static [Field],
}

/// How a value is read. A list is read an item at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Text in which `${...}` means nothing.
    Literal,
    /// Literal text that names a file or directory of a repository, as `path` or `@remote/path`.
    /// TOML can also write one in a remote as a table with `remote` and `path`.
    RepositoryPath,
    /// Text that batfiles evaluates the `${...}` in.
    Template,
    Boolean,
    /// A table of templates with keys of the author's choosing, one to an attribute.
    Templates,
    /// A table of plain TOML values, one to an attribute.
    Data,
}

const fn field(name: &'static str, kind: Kind) -> Field {
    Field {
        name,
        kind,
        fields: &[],
    }
}

const fn literal(name: &'static str) -> Field {
    field(name, Kind::Literal)
}

const fn repository_path(name: &'static str) -> Field {
    field(name, Kind::RepositoryPath)
}

const fn template(name: &'static str) -> Field {
    field(name, Kind::Template)
}

const fn boolean(name: &'static str) -> Field {
    field(name, Kind::Boolean)
}

const GATE: &[Field] = &[literal("when"), literal("unless")];
const GROUP: &[Field] = &[literal("group")];
const FILTER: &[Field] = &[literal("include"), literal("exclude")];
const TRIGGER: &[Field] = &[Field {
    name: "trigger",
    kind: Kind::Literal,
    fields: &[literal("every"), literal("after")],
}];
/// Where a file or archive remote comes from. The two are alternatives, so neither has a position.
const ORIGIN: &[Field] = &[
    template("url"),
    Field {
        name: "release",
        kind: Kind::Template,
        fields: &[
            template("repo"),
            literal("forge"),
            template("tag"),
            template("asset"),
            template("libc"),
            template("glibc-min"),
            literal("verify"),
            template("checksums"),
        ],
    },
    template("sha256"),
];
/// What a command declaration takes, as a variable or as one case of one.
const CAPTURE: &[Field] = &[
    template("command"),
    literal("capture"),
    literal("command-timeout"),
    literal("cache"),
];

const ADDRESS: &[Field] = &[literal("id")];
const FROM_REPOSITORY: &[Field] = &[repository_path("source"), template("dest")];
const CHILDREN: &[Field] = &[repository_path("source-dir"), template("dest-dir")];
const FROM_ELSEWHERE: &[Field] = &[template("source"), template("dest")];

/// Every type of `[actions]` record. An `id` comes before the type.
pub const ACTIONS: &[RecordType] = &[
    RecordType {
        kind: RecordKind::Typed,
        name: "symlink",
        positional: FROM_REPOSITORY,
        attributes: &[GROUP, GATE],
        block: None,
    },
    RecordType {
        kind: RecordKind::Typed,
        name: "symlink-dir",
        positional: CHILDREN,
        attributes: &[GROUP, GATE, &[boolean("dot-prefix")], FILTER],
        block: None,
    },
    RecordType {
        kind: RecordKind::Typed,
        name: "create-dir",
        positional: &[template("dest")],
        attributes: &[GROUP, GATE],
        block: None,
    },
    RecordType {
        kind: RecordKind::Typed,
        name: "copy",
        positional: FROM_REPOSITORY,
        attributes: &[GROUP, GATE, FILTER, TRIGGER],
        block: None,
    },
    RecordType {
        kind: RecordKind::Typed,
        name: "copy-dir",
        positional: CHILDREN,
        attributes: &[GROUP, GATE, &[boolean("dot-prefix")], FILTER, TRIGGER],
        block: None,
    },
    RecordType {
        kind: RecordKind::Typed,
        name: "template",
        positional: FROM_REPOSITORY,
        attributes: &[GROUP, GATE, &[literal("mode")], TRIGGER],
        block: None,
    },
    RecordType {
        kind: RecordKind::Typed,
        name: "edit-config",
        positional: &[template("dest")],
        attributes: &[GROUP, GATE, &[literal("format")], TRIGGER],
        block: Some("values"),
    },
    RecordType {
        kind: RecordKind::Typed,
        name: "fetch-file",
        positional: FROM_ELSEWHERE,
        attributes: &[
            GROUP,
            GATE,
            &[
                template("sha256"),
                boolean("executable"),
                boolean("decompress"),
            ],
            TRIGGER,
        ],
        block: None,
    },
    RecordType {
        kind: RecordKind::Typed,
        name: "fetch-archive",
        positional: FROM_ELSEWHERE,
        attributes: &[
            GROUP,
            GATE,
            &[
                template("sha256"),
                literal("archive-root"),
                literal("executable"),
            ],
            FILTER,
            TRIGGER,
        ],
        block: None,
    },
    RecordType {
        kind: RecordKind::Typed,
        name: "git-clone",
        positional: FROM_ELSEWHERE,
        attributes: &[GROUP, GATE, &[template("ref")]],
        block: None,
    },
    RecordType {
        kind: RecordKind::Typed,
        name: "git-clone-list",
        positional: &[repository_path("source"), template("dest-dir")],
        attributes: &[GROUP, GATE],
        block: None,
    },
    RecordType {
        kind: RecordKind::Typed,
        name: "include-remote",
        positional: &[literal("remote")],
        attributes: &[
            GROUP,
            GATE,
            &[
                literal("install-actions"),
                literal("install-groups"),
                literal("exclude-actions"),
                literal("exclude-groups"),
                field("vars", Kind::Templates),
                field(DATA, Kind::Data),
                literal("pass-data"),
            ],
        ],
        block: None,
    },
    RecordType {
        kind: RecordKind::Typed,
        name: "run",
        positional: &[template("command")],
        attributes: &[
            GROUP,
            GATE,
            &[
                template("cwd"),
                field("env", Kind::Templates),
                literal("command-timeout"),
                boolean("allow-failure"),
            ],
            TRIGGER,
        ],
        block: None,
    },
];

/// Every type of `[remotes]` record.
pub const REMOTES: &[RecordType] = &[
    RecordType {
        kind: RecordKind::Typed,
        name: "git",
        positional: &[template("url")],
        attributes: &[
            &[
                template("ref"),
                boolean("allow-dynamic-vars"),
                boolean("allow-env-templates"),
                boolean("allow-commands"),
            ],
            GATE,
        ],
        block: None,
    },
    RecordType {
        kind: RecordKind::Typed,
        name: "file",
        positional: &[],
        attributes: &[
            ORIGIN,
            &[boolean("executable"), boolean("decompress")],
            GATE,
        ],
        block: None,
    },
    RecordType {
        kind: RecordKind::Typed,
        name: "archive",
        positional: &[],
        attributes: &[
            ORIGIN,
            &[literal("archive-root"), literal("executable")],
            FILTER,
            GATE,
        ],
        block: None,
    },
];

/// A `[forges]` record.
pub const FORGE: RecordType = RecordType {
    kind: RecordKind::Forge,
    name: "a forge",
    positional: &[literal("origin"), literal("api")],
    attributes: &[&[literal("credentials")]],
    block: None,
};

/// A `[vars]` record. One with only a value is that string, and not a table.
pub const VARIABLE: RecordType = RecordType {
    kind: RecordKind::Variable,
    name: "a variable",
    positional: &[template("value")],
    attributes: &[CAPTURE],
    block: Some("cases"),
};

/// One line of a variable's block.
pub const CASE: RecordType = RecordType {
    kind: RecordKind::Case,
    name: "a case",
    positional: &[template("value")],
    attributes: &[&[literal("when")], CAPTURE],
    block: None,
};

/// One entry of a clone list. An `id` comes first, as its label.
pub const ENTRY: RecordType = RecordType {
    kind: RecordKind::CloneList,
    name: "a clone-list entry",
    positional: &[literal("repository")],
    attributes: &[&[literal("ref"), literal("dest-name")], GATE],
    block: None,
};

/// The types of `[default-disabled]` record, and the list each goes in. One with only an `id` is
/// that string, and not a table.
pub const CANDIDATES: &[(&str, RecordType)] = &[
    ("actions", candidate("action")),
    ("groups", candidate("group")),
];

const fn candidate(name: &'static str) -> RecordType {
    RecordType {
        kind: RecordKind::Candidate,
        name,
        positional: ADDRESS,
        attributes: &[GATE],
        block: None,
    }
}
