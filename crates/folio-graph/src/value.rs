//! JSON <-> Relate value conversion. Folio passes parameters and reads rows as `serde_json`.

use std::collections::BTreeMap;
use std::sync::Arc;

use relate::Value;
use serde_json::{Map, Number, Value as Json};

/// JSON → Relate. Integers stay integers; objects become maps.
pub fn to_relate(j: &Json) -> Value {
    match j {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Bool(*b),
        Json::Number(n) => match n.as_i64() {
            Some(i) => Value::Int(i),
            None => Value::Float(n.as_f64().unwrap_or(f64::NAN)),
        },
        Json::String(s) => Value::String(s.as_str().into()),
        Json::Array(a) => Value::List(Arc::new(a.iter().map(to_relate).collect())),
        Json::Object(o) => {
            let m: BTreeMap<String, Value> =
                o.iter().map(|(k, v)| (k.clone(), to_relate(v))).collect();
            Value::Map(Arc::new(m.into()))
        }
    }
}

/// A JSON object of parameters → Relate parameter map. Non-objects give an empty map.
pub fn params(j: &Json) -> BTreeMap<String, Value> {
    match j {
        Json::Object(o) => o.iter().map(|(k, v)| (k.clone(), to_relate(v))).collect(),
        _ => BTreeMap::new(),
    }
}

/// Relate → JSON. Nodes become their property map plus `_labels`; the bulky `embedding`
/// property is dropped. Relationships get `_type`. Exotic values render as strings.
pub fn from_relate(v: &Value) -> Json {
    match v {
        Value::Null => Json::Null,
        Value::Bool(b) => Json::Bool(*b),
        Value::Int(i) => Json::Number((*i).into()),
        Value::Float(f) => Number::from_f64(*f).map(Json::Number).unwrap_or(Json::Null),
        Value::String(s) => Json::String(s.to_string()),
        Value::List(l) => Json::Array(l.iter().map(from_relate).collect()),
        Value::Map(m) => Json::Object(m.iter().map(|(k, v)| (k.clone(), from_relate(v))).collect()),
        Value::Node(n) => {
            let mut o: Map<String, Json> = n
                .properties
                .iter()
                .filter(|(k, _)| k.as_str() != "embedding")
                .map(|(k, v)| (k.clone(), from_relate(v)))
                .collect();
            o.insert(
                "_labels".into(),
                Json::Array(n.labels.iter().map(|l| Json::String(l.clone())).collect()),
            );
            Json::Object(o)
        }
        Value::Relationship(r) => {
            let mut o: Map<String, Json> = r
                .properties
                .iter()
                .map(|(k, v)| (k.clone(), from_relate(v)))
                .collect();
            o.insert("_type".into(), Json::String(r.rel_type.clone()));
            Json::Object(o)
        }
        other => Json::String(other.to_display_string()),
    }
}
