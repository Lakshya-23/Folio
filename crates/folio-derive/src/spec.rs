//! Rule DSL v1 (SPEC §7.2). Rules are data: validated JSON specs, never free-form Cypher.

use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};

use crate::expr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Count,
    Sum,
    Min,
    Max,
    Avg,
    Latest,
    Exists,
    Expr,
    Window,
}

/// Aggregates allowed inside a `window` rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Agg {
    Count,
    Sum,
    Min,
    Max,
    Avg,
    Exists,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum GroupBy {
    #[default]
    Subject,
    Object,
    None,
}

/// Which facts an aggregate rule reads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Match {
    pub predicate: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entity_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object: Option<String>,
    #[serde(default = "yes")]
    pub active_only: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuleSpec {
    pub name: String,
    pub kind: Kind,
    /// Key template with at most one `{placeholder}`, e.g. `rooms_booked:{subject}`.
    pub key: String,
    #[serde(default, rename = "match", skip_serializing_if = "Option::is_none")]
    pub match_: Option<Match>,
    #[serde(default)]
    pub group_by: GroupBy,
    /// `window`: the aggregate and the window length in days (ending at the engine's `now`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agg: Option<Agg>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<f64>,
    /// `expr`: input key templates and the expression over their names.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expr: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// A key template split around its placeholder: `pre{x}suf`.
#[derive(Debug, Clone, PartialEq)]
pub struct Template {
    pub pre: String,
    pub suf: String,
    pub has_slot: bool,
}

impl Template {
    pub fn parse(t: &str) -> Result<Self, String> {
        match (t.find('{'), t.find('}')) {
            (None, None) => Ok(Self {
                pre: t.into(),
                suf: String::new(),
                has_slot: false,
            }),
            (Some(a), Some(b)) if a < b => {
                let suf = &t[b + 1..];
                if suf.contains('{') || suf.contains('}') {
                    return Err(format!("key '{t}' has more than one placeholder"));
                }
                Ok(Self {
                    pre: t[..a].into(),
                    suf: suf.into(),
                    has_slot: true,
                })
            }
            _ => Err(format!("malformed key template '{t}'")),
        }
    }
    pub fn fill(&self, group: &str) -> String {
        if self.has_slot {
            format!("{}{}{}", self.pre, group, self.suf)
        } else {
            self.pre.clone()
        }
    }
    /// The group a concrete key belongs to, if it matches this template.
    pub fn group_of(&self, key: &str) -> Option<String> {
        if !self.has_slot {
            return (key == self.pre).then(String::new);
        }
        let mid = key.strip_prefix(&self.pre)?.strip_suffix(&self.suf)?;
        (!mid.is_empty()).then(|| mid.to_string())
    }
    /// Variable name an `expr` uses for this input: the template text before `:`/`{`.
    pub fn var_name(t: &str) -> String {
        let end = t.find([':', '{']).unwrap_or(t.len());
        t[..end]
            .chars()
            .map(|c| if c.is_alphanumeric() { c } else { '_' })
            .collect()
    }
}

fn ident_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 80
        && s.chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
}

impl RuleSpec {
    pub fn from_json(j: &Json) -> Result<Self, String> {
        let spec: RuleSpec = serde_json::from_value(j.clone()).map_err(|e| e.to_string())?;
        spec.validate()?;
        Ok(spec)
    }

    pub fn is_aggregate(&self) -> bool {
        !matches!(self.kind, Kind::Expr)
    }

    pub fn template(&self) -> Template {
        Template::parse(&self.key).expect("validated")
    }

    /// The aggregate actually computed (`window` → its `agg`).
    pub fn agg(&self) -> Option<Agg> {
        Some(match self.kind {
            Kind::Count => Agg::Count,
            Kind::Sum => Agg::Sum,
            Kind::Min => Agg::Min,
            Kind::Max => Agg::Max,
            Kind::Avg => Agg::Avg,
            Kind::Exists => Agg::Exists,
            Kind::Window => self.agg?,
            Kind::Latest | Kind::Expr => return None,
        })
    }

    pub fn validate(&self) -> Result<(), String> {
        if !ident_ok(&self.name) {
            return Err(format!(
                "rule name '{}' must be [A-Za-z0-9_-]{{1,80}}",
                self.name
            ));
        }
        let t = Template::parse(&self.key)?;
        match self.kind {
            Kind::Expr => {
                if self.match_.is_some() {
                    return Err("expr rules take `inputs`, not `match`".into());
                }
                if self.inputs.is_empty() {
                    return Err("expr rule needs at least one input key".into());
                }
                let src = self.expr.as_deref().ok_or("expr rule needs `expr`")?;
                let e = expr::parse(src).map_err(|e| format!("expr: {e}"))?;
                let names: Vec<String> =
                    self.inputs.iter().map(|i| Template::var_name(i)).collect();
                for i in &self.inputs {
                    let it = Template::parse(i)?;
                    if it.has_slot && !t.has_slot {
                        return Err(format!(
                            "input '{i}' is per-group but key '{}' is not",
                            self.key
                        ));
                    }
                }
                let mut used = Vec::new();
                e.vars(&mut used);
                if let Some(v) = used.iter().find(|v| !names.contains(v)) {
                    return Err(format!(
                        "expr uses '{v}', which is not an input (inputs: {names:?})"
                    ));
                }
            }
            _ => {
                let m = self.match_.as_ref().ok_or("aggregate rule needs `match`")?;
                if m.predicate.trim().is_empty() {
                    return Err("match.predicate is required".into());
                }
                if (self.group_by == GroupBy::None) == t.has_slot {
                    return Err(format!(
                        "key '{}' must have a placeholder iff group_by is subject/object",
                        self.key
                    ));
                }
                if self.kind == Kind::Window {
                    if self.agg.is_none() {
                        return Err("window rule needs `agg`".into());
                    }
                    match self.days {
                        Some(d) if d > 0.0 => {}
                        _ => return Err("window rule needs `days` > 0".into()),
                    }
                }
            }
        }
        Ok(())
    }

    /// Value of a group with no matching facts.
    pub fn empty_value(&self) -> Json {
        match self.agg() {
            Some(Agg::Count) | Some(Agg::Sum) => json!(0),
            Some(Agg::Exists) => json!(false),
            _ => Json::Null,
        }
    }
}

/// JSON Schema for a rule spec (used for structured LLM output in rule extraction).
pub fn json_schema() -> Json {
    json!({
        "type": "object",
        "properties": {
            "name": {"type": "string", "description": "snake_case rule name"},
            "kind": {"type": "string", "enum": ["count","sum","min","max","avg","latest","exists","expr","window"]},
            "key": {"type": "string", "description": "key template, e.g. rooms_booked:{subject}"},
            "match": {"type": "object", "properties": {
                "predicate": {"type": "string"},
                "entity_type": {"type": "string"},
                "object": {"type": "string"},
                "active_only": {"type": "boolean"}
            }, "required": ["predicate"]},
            "group_by": {"type": "string", "enum": ["subject","object","none"]},
            "agg": {"type": "string", "enum": ["count","sum","min","max","avg","exists"]},
            "days": {"type": "number"},
            "inputs": {"type": "array", "items": {"type": "string"}},
            "expr": {"type": "string"},
            "description": {"type": "string"}
        },
        "required": ["name", "kind", "key"]
    })
}
