//! Evaluate a manifest expression to structured data that keeps its types, in the
//! [scope](super::TemplateScope) an inline template on the same record would see.

use std::fmt;

use serde::Deserialize;
use simple_expressions::evaluator::Evaluator;
use simple_expressions::types::expression::Expression;
use simple_expressions::types::primitive::Primitive;
use simple_expressions::types::value::Value;

use super::{TemplateError, TemplateScope};
use crate::manifest::condition::{self, COERCIONS, EvalError, SyntaxError};
use crate::manifest::data::DataValue;

/// An expression, parsed as it is read, whose value is used with its type. One that does not
/// parse is kept with its error, so that manifest validation can report it with its record.
#[derive(Clone, Deserialize)]
#[serde(from = "String")]
pub(crate) struct TypedExpression {
    source: String,
    parsed: Result<Expression, SyntaxError>,
}

impl From<String> for TypedExpression {
    fn from(source: String) -> Self {
        let parsed = condition::parse("expression", &source);
        Self { source, parsed }
    }
}

impl TypedExpression {
    /// The expression exactly as written.
    pub fn source(&self) -> &str {
        &self.source
    }

    /// Why the expression does not parse, if it does not.
    pub fn syntax(&self) -> Result<(), &SyntaxError> {
        self.parsed.as_ref().map(|_| ())
    }

    /// The value, evaluated in `scope`. Lists keep their order, dictionaries their keys, and
    /// scalars their types, at any depth. A value that is or holds anything else, such as a
    /// namespace, a function, or a number that is not finite, is an error.
    pub(super) fn evaluate(
        &self,
        scope: &TemplateScope<'_, '_>,
    ) -> Result<DataValue, TemplateError> {
        let expression = self
            .parsed
            .as_ref()
            .map_err(|error| TemplateError::Syntax(error.clone()))?;
        let value = Evaluator::new_with_coercions(scope, &COERCIONS)
            .evaluate(expression)
            .map_err(|error| TemplateError::from_expression(&error, scope.bindings))?;
        typed(&value).ok_or_else(|| TemplateError::Evaluation {
            position: None,
            error: EvalError::Failed {
                message: NOT_DATA.to_owned(),
            },
        })
    }
}

/// Diagnostic for a value that is not data. Never include the value, which may contain secrets.
const NOT_DATA: &str = "its value is not, or holds something that is not, a string, boolean, \
     finite number, list, or dictionary";

/// `value` as data, or `None` if any part of it is not data. Recursion is bounded: documents and
/// expressions both limit how deeply they nest.
fn typed(value: &Value) -> Option<DataValue> {
    match value {
        Value::Primitive(Primitive::Str(text)) => Some(DataValue::String(text.clone())),
        Value::Primitive(Primitive::Bool(boolean)) => Some(DataValue::Boolean(*boolean)),
        Value::Primitive(Primitive::Int(integer)) => Some(DataValue::Integer(*integer)),
        Value::Primitive(Primitive::Float(float)) => {
            float.is_finite().then_some(DataValue::Float(*float))
        }
        Value::Object(_) => match (value.as_list(), value.as_dict()) {
            (Some(items), _) => items
                .iter()
                .map(typed)
                .collect::<Option<_>>()
                .map(DataValue::List),
            (_, Some(entries)) => entries
                .iter()
                .map(|(key, value)| Some((key.clone(), typed(value)?)))
                .collect::<Option<_>>()
                .map(DataValue::Dictionary),
            (None, None) => None,
        },
    }
}

/// Debug output shows the original expression text.
impl fmt::Debug for TypedExpression {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("TypedExpression")
            .field(&self.source())
            .finish()
    }
}

#[cfg(test)]
mod tests;
