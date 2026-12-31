use super::*;
use crate::manifest::actions::Action;
use crate::manifest::read_action;

/// The trigger of a `run` record with the attribute `trigger`, or the error reading it.
fn trigger(trigger: &str) -> Result<Trigger, String> {
    match read_action(&format!("r: run true {trigger}")) {
        Ok(Action::Run(action)) => Ok(action.trigger),
        Ok(_) => panic!("a run record"),
        Err(error) => Err(error.to_string()),
    }
}

fn id(text: &str) -> ItemId {
    ItemId::try_from(text.to_owned()).expect("a valid ID")
}

#[test]
fn a_run_action_runs_always_unless_it_says_otherwise() {
    let Action::Run(action) = read_action("- run true").expect("parse") else {
        panic!("a run record");
    };
    assert_eq!(action.trigger, Trigger::Always);
    assert!(!action.allow_failure);
    assert_eq!(action.command_timeout, None);
}

#[test]
fn a_copy_or_fetch_action_seeds_missing_content_unless_it_says_otherwise() {
    for record in [
        "- copy a ~/b",
        "- copy-dir a ~/b",
        "- fetch-file https://e.example/a ~/b",
        "- fetch-archive https://e.example/a.tar ~/b",
    ] {
        let read = |record: &str| {
            let action = read_action(record).expect("parse");
            action.trigger().cloned()
        };
        assert_eq!(read(record), Some(Trigger::Missing), "{record}");
        let written = format!("{record} trigger=always");
        assert_eq!(read(&written), Some(Trigger::Always), "{record}");
    }
}

#[test]
fn every_trigger_kind_is_read() {
    assert_eq!(trigger("trigger=missing"), Ok(Trigger::Missing));
    assert_eq!(trigger("trigger=always"), Ok(Trigger::Always));
    assert_eq!(trigger("trigger=bootstrap"), Ok(Trigger::Bootstrap));
    assert_eq!(trigger("trigger=once"), Ok(Trigger::Once));
    assert_eq!(
        trigger("trigger.every=24h"),
        Ok(Trigger::Every(FriendlyDuration::new("24h").expect("valid")))
    );
    assert_eq!(
        trigger("trigger.after=mise"),
        Ok(Trigger::After(vec![AfterTarget::Action(id("mise"))]))
    );
    assert_eq!(
        trigger("trigger.after=[mise, @tools]"),
        Ok(Trigger::After(vec![
            AfterTarget::Action(id("mise")),
            AfterTarget::Remote(id("tools")),
        ]))
    );
}

#[test]
fn a_zero_interval_is_valid() {
    assert!(matches!(trigger("trigger.every=0s"), Ok(Trigger::Every(_))));
}

#[test]
fn malformed_triggers_are_refused() {
    for (written, expected) in [
        ("trigger=daily", "`trigger` must be one of `trigger=always`"),
        ("trigger.after=[]", "an empty `after` list"),
        ("trigger.every=soon", "not a valid duration"),
        ("trigger.before=a", "unknown attribute `trigger.before`"),
        ("trigger.after=@", "`after` target `@`"),
        ("trigger=[always]", "not a list"),
    ] {
        let error = trigger(written).expect_err(written);
        assert!(error.contains(expected), "{written}: {error}");
    }
}

#[test]
fn missing_always_and_bootstrap_keep_no_state() {
    assert!(!Trigger::Missing.keeps_state());
    assert!(!Trigger::Always.keeps_state());
    assert!(!Trigger::Bootstrap.keeps_state());
    assert!(Trigger::Once.keeps_state());
    assert!(Trigger::After(vec![AfterTarget::Remote(id("a"))]).keeps_state());
}

#[test]
fn a_command_is_shown_as_written() {
    let shown = |command: &str| {
        let Action::Run(action) = read_action(&format!("- run {command}")).expect("parse") else {
            panic!("a run record");
        };
        action.command.to_string()
    };
    assert_eq!(shown("\"make ${vars.target}\""), "make ${vars.target}");
    assert_eq!(
        shown("[~/.local/bin/mise, install, 'a b', '']"),
        "~/.local/bin/mise install \"a b\" \"\""
    );
}

#[test]
fn an_empty_command_list_and_a_zero_timeout_are_refused() {
    let error = read_action("- run []").expect_err("empty");
    assert!(error.to_string().contains("nothing to run"), "{error}");
    let error = read_action("- run true command-timeout=0s").expect_err("zero");
    assert!(error.to_string().contains("greater than zero"), "{error}");
}

#[test]
fn a_run_action_reads_its_directory_and_environment() {
    let Action::Run(action) =
        read_action("- run true cwd=~/src env.TOOL_HOME=~/t env.PATH=\"${env.PATH}\"")
            .expect("parse")
    else {
        panic!("a run record");
    };
    assert_eq!(
        action.cwd.as_ref().map(TemplateString::source),
        Some("~/src")
    );
    let names: Vec<&str> = action.env.keys().map(EnvName::as_str).collect();
    assert_eq!(names, ["PATH", "TOOL_HOME"]);
}

#[test]
fn an_environment_name_is_not_empty_and_holds_no_equals_sign() {
    for written in ["env.''=x", "env.'A=B'=x"] {
        let error = read_action(&format!("- run true {written}")).expect_err(written);
        assert!(
            error
                .to_string()
                .contains("is not an environment variable name"),
            "{error}"
        );
    }
    let error = read_action("- run true env.A=[a]").expect_err("a list");
    assert!(
        error
            .to_string()
            .contains("`env.A` must be a string, not a list"),
        "{error}"
    );
}
