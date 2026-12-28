//! Bootstrap candidates declared in `[default-disabled]`. See [the
//! schema](../../docs/repoformat.md#default-disabled-bootstrap-entries).

use std::fmt;

use serde::de::value::MapAccessDeserializer;
use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer};

use super::DeclarationName;
use super::check::check_conditions;
use super::diagnostic::ManifestError;
use crate::manifest::condition::{Condition, Gate};
use crate::manifest::item::{ItemAddress, ItemKind};

/// Action and group candidates for bootstrap disabled state.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) struct DefaultDisabled {
    #[serde(default)]
    pub actions: Vec<DisabledCandidate>,
    #[serde(default)]
    pub groups: Vec<DisabledCandidate>,
}

impl DefaultDisabled {
    /// Reject entries declaring both `when` and `unless`, or a condition that does not parse.
    pub fn validate(&self) -> Result<(), ManifestError> {
        for (kind, entries) in [
            (ItemKind::Action, &self.actions),
            (ItemKind::Group, &self.groups),
        ] {
            for (index, entry) in entries.iter().enumerate() {
                let record = DeclarationName::Candidate {
                    kind,
                    index,
                    address: entry.id.clone(),
                };
                check_conditions(entry.when.as_ref(), entry.unless.as_ref(), &record)?;
            }
        }
        Ok(())
    }
}

/// One element of `actions` or `groups`: a bare address, or a record with `id` and an optional
/// condition. The list it sits in gives its kind.
#[derive(Debug)]
pub(crate) struct DisabledCandidate {
    /// The action or group to start out disabled.
    pub id: ItemAddress,
    /// The condition under which the candidate is offered at all.
    pub when: Option<Condition>,
    /// The condition under which it is not.
    pub unless: Option<Condition>,
}

impl DisabledCandidate {
    /// Return the candidate's condition gate. Call after [`DefaultDisabled::validate`] rejects
    /// simultaneous conditions.
    pub fn gate(&self) -> Option<Gate<'_>> {
        Gate::from_fields(self.when.as_ref(), self.unless.as_ref())
    }
}

/// The record spelling of a [`DisabledCandidate`].
#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct CandidateRecord {
    id: ItemAddress,
    when: Option<Condition>,
    unless: Option<Condition>,
}

impl<'de> Deserialize<'de> for DisabledCandidate {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct CandidateVisitor;

        impl<'de> Visitor<'de> for CandidateVisitor {
            type Value = DisabledCandidate;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an address or a table with `id`")
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<DisabledCandidate, E> {
                let id = ItemAddress::try_from(value.to_owned()).map_err(E::custom)?;
                Ok(DisabledCandidate {
                    id,
                    when: None,
                    unless: None,
                })
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<DisabledCandidate, A::Error> {
                let CandidateRecord { id, when, unless } =
                    CandidateRecord::deserialize(MapAccessDeserializer::new(map))?;
                Ok(DisabledCandidate { id, when, unless })
            }
        }

        deserializer.deserialize_any(CandidateVisitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(document: &str) -> DefaultDisabled {
        toml::from_str(document).expect("a well-formed section")
    }

    fn ids(candidates: &[DisabledCandidate]) -> Vec<String> {
        candidates
            .iter()
            .map(|entry| entry.id.to_string())
            .collect()
    }

    #[test]
    fn a_bare_address_is_an_unconditional_candidate() {
        let section = parse("actions = [\"p10k\", \"corp.zshrc\"]\ngroups = [\"gui\"]\n");

        assert_eq!(ids(&section.actions), ["p10k", "corp.zshrc"]);
        assert_eq!(ids(&section.groups), ["gui"]);
        assert!(
            section
                .actions
                .iter()
                .chain(&section.groups)
                .all(|entry| entry.gate().is_none())
        );
    }

    #[test]
    fn a_record_carries_its_address_and_condition() {
        let section = parse(
            "actions = [{ id = \"p10k\", when = \"slow\" }]\n\
             groups = [{ id = \"gui\", unless = \"facts.os == 'macos'\" }]\n",
        );

        assert_eq!(ids(&section.actions), ["p10k"]);
        assert!(section.actions[0].when.is_some() && section.actions[0].unless.is_none());
        assert_eq!(ids(&section.groups), ["gui"]);
        assert!(section.groups[0].unless.is_some() && section.groups[0].when.is_none());
    }

    #[test]
    fn strings_and_records_mix_within_one_list() {
        let section = parse(
            "actions = [\"p10k\", { id = \"gui-app\", unless = \"work\" }, \"corp.zshrc\"]\n",
        );

        assert_eq!(ids(&section.actions), ["p10k", "gui-app", "corp.zshrc"]);
        assert!(section.actions[0].gate().is_none());
        assert!(section.actions[1].gate().is_some());
        assert!(section.actions[2].gate().is_none());
    }

    #[test]
    fn a_long_record_may_span_lines() {
        let section =
            parse("actions = [\n  {\n    id = \"gui-app\",\n    unless = \"work\",\n  },\n]\n");

        assert_eq!(ids(&section.actions), ["gui-app"]);
        assert!(section.actions[0].unless.is_some());
    }

    #[test]
    fn array_of_tables_entries_are_records_too() {
        let section = parse("[[groups]]\nid = \"gui\"\nwhen = \"work\"\n");

        assert_eq!(ids(&section.groups), ["gui"]);
        assert!(section.groups[0].gate().is_some());
    }

    #[test]
    fn a_malformed_bare_address_is_rejected() {
        let error = toml::from_str::<DefaultDisabled>("actions = [\"core..p10k\"]\n")
            .expect_err("a malformed address");
        assert!(error.to_string().contains("not a valid address"), "{error}");
    }

    #[test]
    fn an_element_that_is_neither_an_address_nor_a_record_is_rejected() {
        let error = toml::from_str::<DefaultDisabled>("groups = [1]\n").expect_err("a number");
        assert!(
            error
                .to_string()
                .contains("an address or a table with `id`"),
            "{error}"
        );
    }

    #[test]
    fn a_candidate_is_named_by_its_kind_and_address() {
        let section = parse("groups = [{ id = \"gui\", when = \"(work\" }]\n");
        let error = section.validate().expect_err("a malformed condition");
        assert!(
            error
                .to_string()
                .starts_with("default-disabled group `gui`: when \"(work\""),
            "{error}"
        );
    }
}
