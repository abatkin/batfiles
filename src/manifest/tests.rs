use std::fmt::Write as _;
use std::path::Path;

use batfiles_format::{Content, Line, Value};

use super::*;

mod records;
mod rewriting;

/// The path spelled `a.b.0.c`, where a number is an index.
fn path(written: &str) -> FieldPath {
    written
        .split('.')
        .fold(FieldPath::default(), |path, step| match step.parse() {
            Ok(index) => path.index(index),
            Err(_) => path.key(step),
        })
}

fn document(text: &str) -> Document {
    Document::from_manifest(text)
        .unwrap_or_else(|error| panic!("{} at {:?}\n{text}", error.message, error.span))
}

/// What `document` declares, for comparison, or what it is refused with.
fn declaration(document: &Document) -> Result<String, String> {
    let fields: ManifestFields = document.read().map_err(|error| error.to_string())?;
    match Manifest::from_fields(fields, ReadAs::Leaf) {
        Ok(manifest) => Ok(format!("{manifest:#?}")),
        Err(error) => Err(error.to_string()),
    }
}

/// What `document` declares, or none if it is refused.
fn declared(document: &Document) -> Option<String> {
    declaration(document).ok()
}

/// What a valid `document` declares.
fn built(document: &Document) -> String {
    declaration(document).unwrap_or_else(|error| panic!("{error}"))
}

fn write(document: &Document) -> String {
    document
        .write(120)
        .unwrap_or_else(|error| panic!("{error:?}"))
}

const TWO_ACTIONS: &str = r##"# variables
[vars]
work: false

# data stays as written
[data]
tokens = [ 1,2 ]   # spaced

[actions]
# installs tools
tools: run
  [
    mise, # the manager
    # everything
    install,
  ]

# edits settings
editor: edit-config
  # the editor's own file
  ~/.config/editor.json
  trigger.after=tools {
  theme = "dark"
  # who I am
  name = "${work}" # a template
}
# the end
"##;

#[test]
fn an_edited_document_is_built_and_written_alike_and_keeps_its_comments() {
    let mut document = document(TWO_ACTIONS);
    let before = built(&document);
    assert_eq!(before.matches("${work}").count(), 1, "{before}");

    let template = document
        .get_mut(&path("actions.1.values.1.template"))
        .expect("the template");
    template.content = Content::String("${work} again".to_owned());

    let written = write(&document);
    let read = self::document(&written);
    let after = built(&document);
    assert_eq!(after, before.replace("${work}", "${work} again"));
    assert_eq!(built(&read), after);

    assert_eq!(
        written,
        r##"# variables
[vars]
work: false

# data stays as written
[data]
tokens = [ 1,2 ]   # spaced

[actions]
# installs tools
tools: run [
  mise, # the manager
  # everything
  install,
]

# edits settings
# the editor's own file
editor: edit-config ~/.config/editor.json trigger.after=tools {
  theme = "dark"
  # who I am
  name = "${work} again" # a template
}
# the end
"##
    );
    assert_eq!(write(&read), written);
}

/// Why `text` is refused as a leaf manifest, and where: `<message> at L:C`, then
/// ` first L:C` for a conflict.
fn located(text: &str) -> String {
    let error = Manifest::parse(text, ReadAs::Leaf).expect_err(text);
    let shown = error.in_file(Path::new("m"));
    let (_, rest) = shown.split_once("at line ").expect("a place");
    let place = rest.split('\n').next().expect("a line");
    let place = place
        .replace(", column ", ":")
        .replace(" (first at line ", " first ")
        .replace(')', "");
    format!("{error} at {place}")
}

/// Check that `text`, without its marks, is refused with `message` at the byte after `▶`, and
/// that the first of a conflict is at the one after `▷`.
#[track_caller]
fn refused_at_mark(text: &str, message: &str) {
    let place = |mark: char| {
        let other = if mark == '▶' { '▷' } else { '▶' };
        let text = text.replace(other, "");
        let before = &text[..text.find(mark)?];
        let line = before.rsplit('\n').next().unwrap_or_default();
        Some(format!(
            "{}:{}",
            before.matches('\n').count() + 1,
            line.chars().count() + 1
        ))
    };
    let mut expected = format!("at {}", place('▶').expect("a mark"));
    if let Some(first) = place('▷') {
        write!(expected, " first {first}").expect("a string");
    }
    let located = located(&text.replace(['▶', '▷'], ""));
    assert!(located.contains(message), "{text}\n{located}");
    assert!(
        located.ends_with(&expected),
        "{text}\n{located}\n{expected}"
    );
}

/// [`refused_at_mark`] for `record` as the second action.
#[track_caller]
fn action_refused(record: &str, message: &str) {
    refused_at_mark(
        &format!(
            "[remotes]\ncore: git u\nfile: file url=https://e.example\n\n\
             [actions]\none: create-dir ~/a\n{record}\nthree: create-dir ~/a\n"
        ),
        message,
    );
}

#[test]
fn a_bad_action_field_is_located_at_its_value() {
    for (record, message) in [
        ("- create-dir ▶[a]", "`dest` must be a string, not a list"),
        ("- create-dir ▶''", "dest is empty"),
        ("▶-a: create-dir ~", "`-a`"),
        ("- create-dir ~ when=▶'a &&'", "when"),
        ("- create-dir ~ ▶wehn=a", "unknown attribute `wehn`"),
        (
            "- create-dir ~ ▷group=a ▶group=b",
            "`group` is written twice",
        ),
        (
            "- create-dir ~ ▷unless=a ▶when=b",
            "both `when` and `unless`",
        ),
        (
            "- create-dir ~ ▷unless=a\n  ▶when=b",
            "both `when` and `unless`",
        ),
        ("- copy ▶../a ~/a", "outside"),
        ("- copy ▶@core/../a ~/a", "outside"),
        ("- copy ▶@none/a ~/a", "does not declare"),
        ("- copy a ~/a include=[a, ▶/b]", "starts with `/`"),
        ("- symlink-dir a ~/a exclude=[a, ▶b/c]", "contains `/`"),
        ("- symlink-dir a ~/a exclude=▶b/c", "contains `/`"),
        ("- symlink-dir ▶@file ~/a", "single file"),
        (
            "- fetch-archive https://e.example ~/a archive-root=▶/",
            "archive-root",
        ),
        (
            "- fetch-file https://e.example/é ~/a executable=▶yes",
            "must be `true` or `false`",
        ),
        ("- run [a, \"▶${\"]", "unclosed interpolation"),
        ("- run [a, ▶[b]]", "a list cannot hold another"),
        ("- run \"▶${\"", "unclosed interpolation"),
        ("- run ▶[]", "nothing to run"),
        ("- run a env.A='' env.B=\"▶${\"", "unclosed interpolation"),
        ("- run a env.▶'A='=x", "variable name"),
        ("- run a command-timeout=▶0s", "greater than zero"),
        ("- run a trigger=▶missing", "cannot be `missing`"),
        ("- run a trigger=▶daily", "must be one of `trigger=always`"),
        ("▶- run a trigger=once", "needs an ID"),
        ("▶two: run", "`command` is missing"),
        ("- ▶ran a", "`ran`"),
        ("▶two:", "type"),
        ("▷two: run a\n▶two: run b", "`two`"),
    ] {
        action_refused(record, message);
    }
}

#[test]
fn a_bad_trigger_is_located_at_the_target_or_field() {
    for (trigger, message) in [
        ("trigger.after=[one, ▶-]", "`after` target `-`"),
        ("trigger.after=▶-", "`after` target `-`"),
        ("trigger.after=[one, ▶three]", "is action 3"),
        ("trigger.after=[one, ▶two]", "the action itself"),
        ("trigger.after=[one, ▶four]", "no action"),
        ("trigger.after=▶four", "no action"),
        ("\n  trigger.after=[one,\n    ▶four]", "no action"),
        ("trigger.after=[@core, ▶@none]", "`none: git <url>`"),
        ("trigger.after=▶[]", "follows nothing"),
        ("trigger.every=▶soon", "not a valid duration"),
        ("trigger.▷every=1h trigger.▶after=one", "not both"),
        ("trigger.▷after=one trigger.▶every=1h", "not both"),
    ] {
        action_refused(&format!("two: run true {trigger}"), message);
    }
}

#[test]
fn a_bad_assignment_is_located_inside_its_action() {
    for (lines, message) in [
        ("  k = 1\n  ▶k", "expected `key = value`"),
        ("  k = 1\n  j = \"▶${\"", "unclosed interpolation"),
        ("  k = 1\n  j = ${1 +▶}", "expected an expression"),
        ("  k = 1\n  j = [1, ▶nan]", "`j[1]` holds NaN"),
        ("  k = { b = [1, ▶nan] }", "`k.b[1]` holds NaN"),
        ("  ▷k = 1\n  ▶k = 2", "`k` more than once"),
        ("  ▷k.a = 1\n  k.b = 1\n  ▶k = {}", "which is inside it"),
    ] {
        action_refused(&format!("- edit-config ~/a.json {{\n{lines}\n}}"), message);
    }
    action_refused("- edit-config ~/a.json ▶{\n}", "the block is empty");
    action_refused("- edit-config ▶~/a.ini {\n  k = 1\n}", "does not end in");
}

#[test]
fn a_bad_inclusion_is_located_at_the_filter_or_override() {
    for (fields, message) in [
        ("▶none", "not declared"),
        ("▶file", "is of type `file`"),
        (
            "core ▷exclude-groups=[] ▶install-groups=[]",
            "both `install-groups` and `exclude-groups`",
        ),
        ("core install-groups=[a, ▶'b c']", "`b c`"),
        ("core vars.a='' vars.b=\"▶${\"", "unclosed interpolation"),
        ("core vars.▶facts=''", "reserved"),
        ("core pass-data=[▷a, b, ▶a]", "more than once"),
        ("core pass-data=[a, ▷b] data.▶b=1", "`data` also writes"),
        ("core data.x=[1, ▶nan]", "data key `x[1]` holds NaN"),
    ] {
        action_refused(&format!("- include-remote {fields}"), message);
    }
}

#[test]
fn a_bad_section_entry_is_located_at_its_field() {
    for (text, message) in [
        ("[remotes]\na: git ▶''\n", "url is empty"),
        ("[remotes]\n▶a: git\n", "`url` is missing"),
        ("[remotes]\n▷a: git u\n▶A: git u\n", "differ only in case"),
        (
            "[remotes]\n▷a: git u\n\n# again\n▶a: git y\n",
            "already in `[remotes]`",
        ),
        ("[remotes]\n▶a: file\n", "neither `url` nor `release`"),
        (
            "[remotes]\na: file ▶release.tag=v1\n",
            "`release.repo` is missing",
        ),
        (
            "[remotes]\na: file ▷url=u ▶release=a/b\n",
            "both `url` and `release`",
        ),
        ("[remotes]\na: file release=▶a\n", "OWNER/REPO"),
        (
            "[remotes]\na: file release.repo=a/b release.tag=▶''\n",
            "tag is empty",
        ),
        (
            "[remotes]\na: file release.repo=a/b release.forge=▶c\n",
            "`[forges]`",
        ),
        (
            "[remotes]\na: file release.repo=a/b release.▷libc=gnu release.▶asset=c\n",
            "`libc` and `asset`",
        ),
        (
            "[forges]\n▶github: https://a.example https://a.example\n",
            "built in",
        ),
        (
            "[forges]\na: https://a.example ▶ftp://a.example\n",
            "not an http",
        ),
        (
            "[forges]\na: https://a.example ▶https://b.example credentials=git\n",
            "elsewhere",
        ),
        ("[default-disabled]\naction a\naction ▶b..c\n", "`b..c`"),
        (
            "[default-disabled]\ngroup a\ngroup b when=▶'('\n",
            "group `b`",
        ),
        (
            "[data]\na = 1\nb = [1, ▶2026-01-01]\n",
            "`b[1]` holds a date",
        ),
        ("[data]\n▷a = 1\n▶a = 2\n", "duplicate key"),
        ("[vars]\na: ''\n\n▶[actoins]\n", "actoins"),
        ("[▷vars]\na: ''\n\n[▶vars]\n", "already a section"),
    ] {
        refused_at_mark(text, message);
    }
}

#[test]
fn a_bad_variable_is_located_in_its_case() {
    for (vars, message) in [
        ("a: ▶[b]", "a variable holds one string"),
        ("a: ''\nb: \"▶${\"", "unclosed interpolation"),
        ("▶a: cache=1h", "needs a value, `command=`, or a block"),
        ("a: b ▶cache=1h", "already has a value"),
        ("a: command=b command-timeout=▶0s", "greater than zero"),
        ("a: command=▶[]", "nothing to run"),
        ("a: ▷cache=1h ▶{\n  b\n}", "beside a block of cases"),
        ("a: ▶{\n}", "the block is empty"),
        ("a: {\n  ▶b\n  c\n}", "case 1 has no `when`"),
        (
            "a: {\n  b when=c\n  ▶when=d\n}",
            "neither a value nor a `command=`",
        ),
        ("a: {\n  b when=c\n  ▷d ▶cache=1h\n}", "beside a value"),
        ("a: {\n  b when=c\n  \"▶${\"\n}", "unclosed interpolation"),
        ("a: {\n  b when=c\n  d when=▶'('\n}", "case 2: when"),
        (
            "a: {\n  command=b cache=▶XX\n}",
            "`XX` is not a valid duration",
        ),
        ("a: {\n  b ▶unless=c\n}", "a case takes no `unless`"),
    ] {
        refused_at_mark(&format!("[vars]\n{vars}\n"), message);
    }
}

/// A placeholder that is only text is that text after the syntax's escapes.
#[test]
fn a_literal_placeholder_in_a_template_is_the_text_it_was_written_as() {
    for (written, literal) in [
        ("'${x}'", Some("${x}")),
        ("\"$${x}\"", Some("${x}")),
        ("$${x}", Some("${x}")),
        ("'$${x}'", Some("$${x}")),
        ("'${x'", Some("${x")),
        ("'$$${'", Some("$$${")),
        ("\"Sam's $${w}\"", Some("Sam's ${w}")),
        ("\"$${x} ${y}\"", None),
        ("${x}", None),
    ] {
        let manifest =
            Manifest::parse(&format!("[vars]\na: {written}\n"), ReadAs::Leaf).expect(written);
        let [VarSpec::Static(value)] = &manifest.vars.values().collect::<Vec<_>>()[..] else {
            panic!("{written} is not a static value");
        };
        assert_eq!(value.literal(), literal, "{written}");
    }
}
