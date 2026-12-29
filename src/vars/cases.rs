//! A variable chosen by case: the first case whose guard holds decides its value, and only that
//! case's payload is evaluated. See [variables chosen by
//! case](../../docs/variables.md#variables-chosen-by-case).

use std::collections::BTreeSet;
use std::rc::Rc;

use crate::manifest::condition::{Bindings, Condition, HostNamespaces};
use crate::manifest::file::ManifestFormat;
use crate::manifest::item::ItemId;
use crate::manifest::template::{EnvAccess, TemplateString};
use crate::vars::dynamic::{DynamicDeclaration, ResolvedDynamicVar};
use crate::vars::scope::{NoValue, Resolved, VarScope};

/// One manifest's list of cases for a variable, in written order. Never empty, and only the
/// last case may lack a guard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CaseDeclaration {
    cases: Vec<Case>,
}

/// One case: an optional guard and what the variable is when the case is chosen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Case {
    pub when: Option<Condition>,
    pub payload: Payload,
}

/// What a chosen case makes its variable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Payload {
    /// A template, evaluated as a static `[vars]` value is.
    Value(TemplateString),
    /// A command, resolved as a dynamic declaration is.
    Dynamic(DynamicDeclaration),
    /// A command declared by `remote`, which may not run dynamic-variable commands. Kept for
    /// the variables its fields name; chosen, it leaves the variable with no value.
    Refused {
        declaration: DynamicDeclaration,
        remote: ItemId,
        /// The format of the leaf's manifest, where the permission would be written.
        leaf: ManifestFormat,
    },
}

/// What selecting among a declaration's cases produced in one scope.
#[derive(Debug)]
pub(crate) struct Selection {
    pub resolved: Resolved,
    /// The variables the guards evaluated and the chosen payload read themselves.
    pub reads: BTreeSet<String>,
    /// What the chosen case's dynamic declaration resolved to, if it was one and resolved.
    pub dynamic: Option<ResolvedDynamicVar>,
    /// The chosen case, if one was.
    pub chosen: Option<Chosen>,
}

/// The case a selection chose, as a listing describes it.
#[derive(Debug, Clone)]
pub(crate) struct Chosen {
    /// One-based, in written order.
    pub number: usize,
    /// The chosen value's template, when it holds `${...}`.
    pub template: Option<TemplateString>,
    /// Why the chosen payload has no value, without the case's number, unless it resolved a
    /// dynamic declaration, whose state already says why.
    pub reason: Option<NoValue>,
}

impl CaseDeclaration {
    pub fn new(cases: Vec<Case>) -> Self {
        Self { cases }
    }

    /// The variables every guard and every payload reads by name, chosen or not.
    pub fn variables(&self) -> BTreeSet<&str> {
        self.cases
            .iter()
            .flat_map(|case| {
                let guard = case.when.iter().flat_map(Condition::variables);
                let payload = match &case.payload {
                    Payload::Value(template) => template.variables(),
                    Payload::Dynamic(declaration) | Payload::Refused { declaration, .. } => {
                        declaration.variables()
                    }
                };
                guard.chain(payload)
            })
            .collect()
    }

    /// A declaration that might capture, so that its scope loads the cache before anything is
    /// captured.
    pub fn may_capture(&self) -> Option<&DynamicDeclaration> {
        self.cases.iter().find_map(|case| match &case.payload {
            Payload::Dynamic(declaration) => Some(declaration),
            Payload::Value(_) | Payload::Refused { .. } => None,
        })
    }

    /// Choose the first case whose guard holds in `scope`, the declaring scope, against `host`,
    /// and evaluate only that case's payload there, reading `env` as `env` permits. A guard that
    /// cannot be evaluated stops selection, and so does a chosen payload that has no value: the
    /// variable then has no value.
    ///
    /// Every variable a guard or payload names must already be evaluated in `scope`.
    pub fn select(
        &self,
        scope: &Rc<VarScope>,
        host: &HostNamespaces,
        env: EnvAccess<'_>,
    ) -> Selection {
        let mut reads = BTreeSet::new();
        for (index, case) in self.cases.iter().enumerate() {
            let number = index + 1;
            if let Some(when) = &case.when {
                let bindings = Bindings::new(scope, host);
                let holds = when.holds(&bindings);
                reads.extend(bindings.reads());
                match holds {
                    Ok(true) => {}
                    Ok(false) => continue,
                    Err(error) => {
                        return Selection {
                            resolved: Err(NoValue::guard(number, &error)),
                            reads,
                            dynamic: None,
                            chosen: None,
                        };
                    }
                }
            }
            return Self::evaluate(number, &case.payload, scope, host, env, reads);
        }
        Selection {
            resolved: Err(NoValue::unmatched()),
            reads,
            dynamic: None,
            chosen: None,
        }
    }

    /// Case `number`'s `payload`, evaluated in `scope` after its guard read `reads`.
    fn evaluate(
        number: usize,
        payload: &Payload,
        scope: &Rc<VarScope>,
        host: &HostNamespaces,
        env: EnvAccess<'_>,
        mut reads: BTreeSet<String>,
    ) -> Selection {
        let (resolved, dynamic, template) = match payload {
            Payload::Value(template) => {
                let (resolved, read) = scope.evaluate(template, env, host);
                reads.extend(read);
                let template = template.literal().is_none().then(|| template.clone());
                (resolved, None, template)
            }
            Payload::Dynamic(declaration) => {
                let (resolved, read) = declaration.resolve(scope, host, env);
                reads.extend(read);
                let value = resolved
                    .value
                    .clone()
                    .ok_or_else(|| NoValue::dynamic(&resolved));
                (value, Some(resolved), None)
            }
            Payload::Refused { remote, leaf, .. } => {
                (Err(NoValue::refused(remote, *leaf)), None, None)
            }
        };
        let reason = resolved
            .as_ref()
            .err()
            .filter(|_| dynamic.is_none())
            .cloned();
        Selection {
            resolved: resolved.map_err(|reason| NoValue::case(number, &reason)),
            reads,
            dynamic,
            chosen: Some(Chosen {
                number,
                template,
                reason,
            }),
        }
    }
}
