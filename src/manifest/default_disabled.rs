//! Bootstrap candidates declared in `[default-disabled]`. See [the
//! schema](../../docs/repoformat.md#default-disabled-bootstrap-entries).

use serde::Deserialize;

use crate::manifest::condition::{Condition, Gate};
use crate::manifest::item::{ItemAddress, ItemKind};

/// One record of `[default-disabled]`: an action or a group to start out disabled.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) struct DisabledCandidate {
    #[serde(rename = "type")]
    pub kind: ItemKind,
    pub id: ItemAddress,
    /// The condition under which the candidate is offered at all.
    pub when: Option<Condition>,
    /// The condition under which it is not.
    pub unless: Option<Condition>,
}

impl DisabledCandidate {
    /// Return the candidate's condition gate. A validated one has at most one condition.
    pub fn gate(&self) -> Option<Gate<'_>> {
        Gate::from_fields(self.when.as_ref(), self.unless.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::{Manifest, ReadAs};

    /// The candidates that the records of `[default-disabled]` name, or its whole error message.
    fn parse(records: &str) -> Result<Vec<DisabledCandidate>, String> {
        Manifest::parse(&format!("[default-disabled]\n{records}\n"), ReadAs::Leaf)
            .map(|manifest| manifest.default_disabled)
            .map_err(|error| error.to_string())
    }

    #[test]
    fn a_record_carries_its_kind_address_and_condition() {
        let candidates = parse(
            "action p10k\ngroup gui unless=\"facts.os == 'macos'\"\naction corp.zshrc when=slow",
        )
        .expect("well-formed records");
        let shown: Vec<_> = candidates
            .iter()
            .map(|entry| {
                (
                    entry.kind,
                    entry.id.to_string(),
                    entry.when.is_some(),
                    entry.unless.is_some(),
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                (ItemKind::Action, "p10k".to_owned(), false, false),
                (ItemKind::Group, "gui".to_owned(), false, true),
                (ItemKind::Action, "corp.zshrc".to_owned(), true, false),
            ]
        );
    }

    #[test]
    fn a_malformed_address_is_rejected() {
        let error = parse("action core..p10k").expect_err("a malformed address");
        assert!(error.contains("not a valid address"), "{error}");
        let error = parse("group [gui]").expect_err("a list");
        assert!(error.contains("`group` takes one address"), "{error}");
    }

    #[test]
    fn a_candidate_is_named_by_its_kind_and_address() {
        let error = parse("group gui when='(work'").expect_err("a malformed condition");
        assert!(
            error.starts_with("default-disabled group `gui`: when \"(work\""),
            "{error}"
        );
    }
}
