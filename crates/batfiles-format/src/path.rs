//! Where in a document a field is, by the keys and indices that lead to it.

/// One step into a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Into a table, by key.
    Key(String),
    /// Into a list, counted from zero.
    Index(usize),
}

/// The steps from the top of a document to a field, record, or list item. The empty path is the
/// whole document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FieldPath(Vec<Step>);

impl From<Vec<Step>> for FieldPath {
    fn from(steps: Vec<Step>) -> Self {
        Self(steps)
    }
}

impl FieldPath {
    /// This path followed by `key`.
    #[must_use]
    pub fn key(mut self, key: &str) -> Self {
        self.0.push(Step::Key(key.to_owned()));
        self
    }

    /// This path followed by the item at `index`, counted from zero.
    #[must_use]
    pub fn index(mut self, index: usize) -> Self {
        self.0.push(Step::Index(index));
        self
    }

    pub fn steps(&self) -> &[Step] {
        &self.0
    }

    /// Put `step` before the steps this path already has.
    pub(crate) fn enter(&mut self, step: Step) {
        self.0.insert(0, step);
    }
}

/// Which part of a field to point at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// The key it is written under. A list item has none, so its value stands in.
    Key,
    Value,
}
