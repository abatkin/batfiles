//! The structured data one scope's expressions read as `data`: whole top-level keys, each from
//! the highest layer that writes it. See
//! [data precedence](../../docs/environment.md#data-precedence).

use std::any::Any;
use std::collections::BTreeMap;
use std::path::Path;
use std::rc::Rc;

use simple_expressions::types::error::{ErrorKind, Result as ExpressionResult};
use simple_expressions::types::object::Object;
use simple_expressions::types::value::Value;

use crate::error::Error;
use crate::filesystem::tomlfile;
use crate::manifest::data::DataTable;

/// Machine-local `data.toml`: values that replace the leaf manifest's `[data]` keys. Batfiles
/// only reads it.
pub(crate) struct MachineData;

impl MachineData {
    /// The document's file name; [`MachineRoots`](crate::location::MachineRoots) decides its
    /// directory.
    pub const FILE_NAME: &'static str = "data.toml";

    /// Load the document, treating a missing file as no values.
    pub fn load(path: &Path) -> Result<DataTable, Error> {
        let text = match tomlfile::read_text(path) {
            Err(error) if error.is_not_found() => return Ok(DataTable::default()),
            read => read?,
        };
        DataTable::parse(&text).map_err(|source| Error::Manifest {
            path: path.to_path_buf(),
            source: Box::new(source),
        })
    }
}

/// One scope's effective data. Clones share it.
#[derive(Debug, Clone, Default)]
pub(crate) struct ScopeData {
    namespace: Rc<Namespace>,
}

impl ScopeData {
    /// The leaf's data: each key of `machine` replaces the whole value `manifest` has there.
    pub fn leaf(manifest: &DataTable, machine: &DataTable) -> Self {
        Self::of(manifest.values().chain(machine.values()))
    }

    /// An opened inclusion's data: its own manifest's, with each key of the inclusion's
    /// `literal` data, and each key `passed` from the `leaf`'s effective data, replacing the
    /// whole value there. Fails with the first passed key `leaf` does not have. Validation has
    /// refused a key both passed and written in `literal`.
    pub fn included<'a>(
        manifest: &DataTable,
        literal: &DataTable,
        passed: &'a [String],
        leaf: &Self,
    ) -> Result<Self, &'a str> {
        let passed = passed
            .iter()
            .map(|key| match leaf.namespace.entries.get(key) {
                Some(value) => Ok((key.clone(), value.clone())),
                None => Err(key.as_str()),
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self::of(
            manifest.values().chain(literal.values()).chain(passed),
        ))
    }

    /// Data holding `entries`, the last value for each key.
    fn of(entries: impl Iterator<Item = (String, Value)>) -> Self {
        Self {
            namespace: Rc::new(Namespace {
                entries: entries.collect(),
            }),
        }
    }

    /// The namespace expressions read as `data`.
    pub fn namespace(&self) -> Value {
        Value::Object(Rc::<Namespace>::clone(&self.namespace))
    }
}

/// Looks up top-level data keys as members and by string index. A missing key is an evaluation
/// error. It is not a dictionary: only its values are iterated, rendered, or have methods.
#[derive(Debug, Default)]
struct Namespace {
    entries: BTreeMap<String, Value>,
}

impl Object for Namespace {
    fn type_name(&self) -> &'static str {
        "data namespace"
    }

    /// A member is written in the expression, so an error can name it.
    fn get_member(&self, name: &str) -> ExpressionResult<Value> {
        self.entries
            .get(name)
            .cloned()
            .ok_or_else(|| ErrorKind::Custom(format!("`data` has no key `{name}`")).into())
    }

    /// A key may have been computed, so an error does not name it.
    fn get_key_value(&self, key: &str) -> ExpressionResult<Value> {
        self.entries.get(key).cloned().ok_or_else(|| {
            ErrorKind::Custom("`data` has no entry for the key looked up in it".to_owned()).into()
        })
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(document: &str) -> DataTable {
        toml::from_str(document).expect("valid data")
    }

    /// The top-level value `key`, or `None` if it is missing.
    fn get(data: &ScopeData, key: &str) -> Option<Value> {
        data.namespace().get_member(key).ok()
    }

    fn only(document: &str, key: &str) -> Option<Value> {
        get(
            &ScopeData::leaf(&table(document), &DataTable::default()),
            key,
        )
    }

    #[test]
    fn a_machine_key_replaces_the_whole_value_however_it_is_spelled() {
        let manifest =
            table("timeout = 30\nlist = [1, 2]\n[models]\nbest = 'big'\nworst = 'small'\n");
        for machine in [
            "models.best = 'okay'",
            "models = { best = 'okay' }",
            "[models]\nbest = 'okay'",
        ] {
            let data = ScopeData::leaf(&manifest, &table(machine));
            assert_eq!(
                get(&data, "models"),
                only("models = { best = 'okay' }", "models")
            );
            assert_eq!(get(&data, "timeout"), Some(Value::from(30i64)));
        }
        let data = ScopeData::leaf(&manifest, &table("models = []\nlist = false\nnew = 'x'\n"));
        assert_eq!(get(&data, "models"), only("x = []", "x"));
        assert_eq!(get(&data, "list"), Some(Value::from(false)));
        assert_eq!(get(&data, "new"), Some(Value::from("x")));
    }

    #[test]
    fn an_inclusion_holds_its_own_data_and_only_what_it_is_given() {
        let leaf = ScopeData::leaf(
            &table("models = ['a']\nsecret = 'leaf'\n"),
            &table("models = ['machine']\n"),
        );
        let data = ScopeData::included(
            &table("models = ['own', 'own']\npackages = ['git']\nkept = 1\n"),
            &table("packages = []\n"),
            &["models".to_owned()],
            &leaf,
        )
        .expect("every key exists");
        assert_eq!(get(&data, "models"), only("x = ['machine']", "x"));
        assert_eq!(get(&data, "packages"), only("x = []", "x"));
        assert_eq!(get(&data, "kept"), Some(Value::from(1i64)));
        assert_eq!(get(&data, "secret"), None);
    }

    #[test]
    fn a_passed_key_the_leaf_lacks_is_named_and_never_split_into_a_path() {
        let leaf = ScopeData::leaf(&table("a = { b = 1 }"), &DataTable::default());
        let none = DataTable::default();
        assert_eq!(
            ScopeData::included(&none, &none, &["a".to_owned(), "a.b".to_owned()], &leaf)
                .expect_err("no such key"),
            "a.b"
        );
    }
}
