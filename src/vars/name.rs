//! User-variable names.

use std::borrow::Borrow;
use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, de};
use thiserror::Error;

/// A user-variable name matching `[A-Za-z_][A-Za-z0-9_]*`, excluding [`RESERVED`] identifiers.
/// Deserialization validates the name; serialization writes its string value.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub(crate) struct VarName(String);

/// Why a candidate user-variable name was rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub(crate) enum VarNameError {
    #[error(
        "a variable name must start with a letter or underscore, \
         followed by letters, digits, or underscores"
    )]
    Invalid,

    #[error(
        "`facts`, `env`, `vars`, `data`, `true`, and `false` are reserved by the expression \
         language"
    )]
    Reserved,
}

/// Reserved namespace names and boolean literals that cannot be user-variable names.
const RESERVED: [&str; 6] = ["facts", "env", "vars", "data", "true", "false"];

/// Validate variable-name syntax and reject reserved identifiers.
fn validate(name: &str) -> Result<(), VarNameError> {
    let mut rest = name.chars();
    match rest.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' => {}
        _ => return Err(VarNameError::Invalid),
    }
    if !rest.all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(VarNameError::Invalid);
    }
    if RESERVED.contains(&name) {
        return Err(VarNameError::Reserved);
    }
    Ok(())
}

impl VarName {
    /// The name itself.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Borrow the name as text for map lookups, preserving string ordering.
impl Borrow<str> for VarName {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for VarName {
    type Error = VarNameError;

    fn try_from(name: String) -> Result<Self, Self::Error> {
        validate(&name)?;
        Ok(Self(name))
    }
}

/// The error names the rejected name, which a document's own errors do not quote.
impl<'de> Deserialize<'de> for VarName {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        let shown = name.escape_debug().to_string();
        Self::try_from(name)
            .map_err(|error| de::Error::custom(format!("invalid variable name `{shown}`: {error}")))
    }
}

impl fmt::Display for VarName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn checked(name: &str) -> Result<VarName, VarNameError> {
        VarName::try_from(name.to_owned())
    }

    #[test]
    fn a_name_starts_with_a_letter_or_an_underscore() {
        assert!(checked("editor").is_ok());
        assert!(checked("_hidden").is_ok());
        assert_eq!(checked("1up"), Err(VarNameError::Invalid));
        assert_eq!(checked("-x"), Err(VarNameError::Invalid));
    }

    #[test]
    fn later_characters_are_letters_digits_or_underscores() {
        assert!(checked("EDITOR_2").is_ok());
        assert_eq!(checked("has-dash"), Err(VarNameError::Invalid));
        assert_eq!(checked("has.dot"), Err(VarNameError::Invalid));
        assert_eq!(checked("has space"), Err(VarNameError::Invalid));
    }

    #[test]
    fn an_empty_name_is_invalid() {
        assert_eq!(checked(""), Err(VarNameError::Invalid));
    }

    #[test]
    fn the_expression_keywords_are_reserved() {
        // Keep expected names independent of `RESERVED` to detect accidental removals.
        for reserved in ["facts", "env", "vars", "data", "true", "false"] {
            assert_eq!(
                checked(reserved),
                Err(VarNameError::Reserved),
                "`{reserved}` should be reserved"
            );
        }
    }

    #[test]
    fn a_name_is_case_sensitive() {
        assert_ne!(
            checked("Editor").expect("valid"),
            checked("editor").expect("valid")
        );
    }

    #[test]
    fn a_rejection_explains_the_rule_it_broke() {
        assert!(
            VarNameError::Invalid
                .to_string()
                .starts_with("a variable name must start with")
        );
        assert!(VarNameError::Reserved.to_string().contains("`facts`"));
    }

    #[test]
    fn a_name_deserializes_as_the_key_of_a_map() {
        let map: BTreeMap<VarName, String> =
            toml::from_str("work = \"true\"\nprofile = \"personal\"\n").expect("deserialize");
        assert_eq!(
            map.keys().map(VarName::to_string).collect::<Vec<_>>(),
            ["profile", "work"]
        );
    }

    #[test]
    fn an_invalid_key_fails_the_document_that_holds_it() {
        let error = toml::from_str::<BTreeMap<VarName, String>>("1up = \"x\"\n")
            .expect_err("an invalid name should not deserialize");
        assert!(
            error
                .to_string()
                .contains("a variable name must start with"),
            "{error}"
        );
    }
}
