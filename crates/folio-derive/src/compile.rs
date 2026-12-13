//! Aggregate rule → one parameterized Cypher query returning `(grp, value, inputs)`.
//! Only fixed clause shapes are emitted; every user-supplied value is a `$parameter`.

use serde_json::{Value as Json, json};

use crate::spec::{Agg, GroupBy, Kind, RuleSpec};

#[derive(Debug, Clone, PartialEq)]
pub struct Compiled {
    pub cypher: String,
    pub params: Json,
}

/// Compile an aggregate (non-`expr`) rule. `group` restricts to one group; `now` is the
/// window end (RFC 3339) for `window` rules.
pub fn compile(spec: &RuleSpec, session: &str, group: Option<&str>, now: &str) -> Compiled {
    compile_at(spec, session, group, now, None)
}

/// Like [`compile`], but with `as_of` the rule reads the facts that were valid at that time
/// (asserted by then and not yet superseded or retracted) instead of the active ones.
pub fn compile_at(spec: &RuleSpec, session: &str, group: Option<&str>, now: &str, as_of: Option<&str>) -> Compiled {
    let m = spec.match_.as_ref().expect("aggregate rule has match");
    let grp = match spec.group_by {
        GroupBy::Subject => "f.subject",
        GroupBy::Object => "f.object",
        GroupBy::None => "''",
    };
    let mut wh = vec![
        "f.session = $session".to_string(),
        "f.predicate = $predicate".to_string(),
        "coalesce(f.negated, false) = false".to_string(),
    ];
    let mut p = json!({"session": session, "predicate": m.predicate});
    match as_of {
        Some(t) => {
            wh.push("f.valid_from <= $as_of AND (f.valid_to IS NULL OR f.valid_to > $as_of)".into());
            p["as_of"] = json!(t);
        }
        None if m.active_only => wh.push("f.active = true".into()),
        None => {}
    }
    if let Some(et) = &m.entity_type {
        wh.push("f.entity_type = $entity_type".into());
        p["entity_type"] = json!(et);
    }
    if let Some(s) = &m.subject {
        wh.push("f.subject = $subject".into());
        p["subject"] = json!(s);
    }
    if let Some(o) = &m.object {
        wh.push("f.object = $object".into());
        p["object"] = json!(o);
    }
    if spec.kind == Kind::Window {
        let days = spec.days.unwrap_or(0.0);
        let end = chrono::DateTime::parse_from_rfc3339(now)
            .map(|d| d.with_timezone(&chrono::Utc))
            .unwrap_or_else(|_| chrono::Utc::now());
        let start = end - chrono::Duration::milliseconds((days * 86_400_000.0) as i64);
        wh.push("f.valid_from >= $since AND f.valid_from <= $until".into());
        p["since"] = json!(start.to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
        p["until"] = json!(end.to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
    }
    if let Some(g) = group
        && spec.group_by != GroupBy::None
    {
        wh.push(format!("{grp} = $grp"));
        p["grp"] = json!(g);
    }
    let head = format!(
        "MATCH (f:Fact) WHERE {} WITH {grp} AS grp, f WHERE grp IS NOT NULL",
        wh.join(" AND ")
    );
    let tail = match spec.agg() {
        Some(Agg::Count) => "RETURN grp, count(f) AS value, collect(f.id) AS inputs",
        Some(Agg::Sum) => {
            "RETURN grp, sum(coalesce(f.value_num, 0)) AS value, collect(f.id) AS inputs"
        }
        Some(Agg::Min) => "RETURN grp, min(f.value_num) AS value, collect(f.id) AS inputs",
        Some(Agg::Max) => "RETURN grp, max(f.value_num) AS value, collect(f.id) AS inputs",
        Some(Agg::Avg) => "RETURN grp, avg(f.value_num) AS value, collect(f.id) AS inputs",
        Some(Agg::Exists) => "RETURN grp, count(f) > 0 AS value, collect(f.id) AS inputs",
        None => {
            "WITH grp, f ORDER BY f.valid_from DESC, f.recorded_at DESC, f.id DESC \
             WITH grp, collect(f) AS fs WITH grp, fs[0] AS top \
             RETURN grp, CASE WHEN top.value_num IS NULL THEN top.object ELSE top.value_num END AS value, [top.id] AS inputs"
        }
    };
    Compiled {
        cypher: format!("{head} {tail} ORDER BY grp"),
        params: p,
    }
}
