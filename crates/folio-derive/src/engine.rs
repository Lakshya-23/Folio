//! The Derive engine: fact writes (with supersede), stale propagation over reverse
//! `DERIVED_FROM` paths, recompute in rule-level (topological) order, `explain`, `verify`.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use folio_graph::{Exec, Graph, Label, Rel, SharedEmbedder, Tx};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};

use crate::compile::{compile, compile_at};
use crate::expr::{self, num};
use crate::spec::{GroupBy, RuleSpec, Template};
use crate::{DeriveError, Result};

/// A fact to assert.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NewFact {
    pub subject: String,
    pub predicate: String,
    #[serde(default)]
    pub object: Option<String>,
    #[serde(default)]
    pub value_num: Option<f64>,
    /// Type of the subject (rules can match on it).
    #[serde(default)]
    pub entity_type: Option<String>,
    /// RFC 3339; defaults to the engine clock.
    #[serde(default)]
    pub valid_from: Option<String>,
    #[serde(default)]
    pub confidence: Option<f64>,
    /// Functional predicates hold one value per subject: a new fact supersedes all active
    /// `(subject, predicate)` facts. Otherwise only the same `(subject, predicate, object)`.
    #[serde(default)]
    pub functional: bool,
    /// Event/Artifact id this fact was extracted from (`EXTRACTED_FROM`).
    #[serde(default)]
    pub source: Option<String>,
}

/// Retract active facts (`object: None` = every object). Recorded as a negated fact that
/// `SUPERSEDES` what it retracts.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Retraction {
    pub subject: String,
    pub predicate: String,
    #[serde(default)]
    pub object: Option<String>,
    #[serde(default)]
    pub valid_from: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum FactOp {
    Assert(NewFact),
    Retract(Retraction),
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Report {
    pub facts: Vec<String>,
    pub superseded: usize,
    pub rules_evaluated: usize,
    pub recomputed: usize,
    pub stale_marked: usize,
    /// Keys whose value or inputs changed (incl. created).
    pub changed: Vec<String>,
    pub depth: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Mismatch {
    pub key: String,
    pub stored: Json,
    pub expected: Json,
    pub stale: bool,
}

/// Rules of one session with their topological levels.
struct RuleSet {
    rules: BTreeMap<String, RuleSpec>,
    level: HashMap<String, usize>,
}

impl RuleSet {
    fn new(rules: Vec<RuleSpec>) -> Result<Self> {
        let rules: BTreeMap<String, RuleSpec> =
            rules.into_iter().map(|r| (r.name.clone(), r)).collect();
        let mut level = HashMap::new();
        for name in rules.keys() {
            Self::level_of(&rules, name, &mut level, &mut Vec::new())?;
        }
        Ok(Self { rules, level })
    }

    fn producer<'a>(rules: &'a BTreeMap<String, RuleSpec>, input: &str) -> Option<&'a RuleSpec> {
        let it = Template::parse(input).ok()?;
        rules.values().find(|r| {
            let t = r.template();
            t.pre == it.pre && t.suf == it.suf && t.has_slot == it.has_slot
        })
    }

    fn level_of(
        rules: &BTreeMap<String, RuleSpec>,
        name: &str,
        memo: &mut HashMap<String, usize>,
        path: &mut Vec<String>,
    ) -> Result<usize> {
        if let Some(l) = memo.get(name) {
            return Ok(*l);
        }
        if path.iter().any(|p| p == name) {
            return Err(DeriveError::Invalid(format!(
                "rule cycle: {} -> {name}",
                path.join(" -> ")
            )));
        }
        let r = &rules[name];
        let mut l = 0;
        if !r.is_aggregate() {
            path.push(name.to_string());
            for i in &r.inputs {
                if let Some(p) = Self::producer(rules, i) {
                    l = l.max(Self::level_of(rules, &p.name.clone(), memo, path)? + 1);
                } else {
                    l = l.max(1);
                }
            }
            path.pop();
        }
        memo.insert(name.to_string(), l);
        Ok(l)
    }

    /// `(expr rule, group)` pairs that read `key`.
    fn dependents(&self, key: &str) -> Vec<(String, Option<String>)> {
        let mut out = Vec::new();
        for r in self.rules.values().filter(|r| !r.is_aggregate()) {
            for i in &r.inputs {
                let t = Template::parse(i).expect("validated");
                if let Some(g) = t.group_of(key) {
                    // A global input feeds every group of a per-group rule (None = all groups).
                    let grp = if t.has_slot {
                        Some(g)
                    } else if r.template().has_slot {
                        None
                    } else {
                        Some(String::new())
                    };
                    out.push((r.name.clone(), grp));
                }
            }
        }
        out
    }
}

type Dirty = BTreeMap<usize, BTreeSet<(String, String)>>;

pub struct Derive {
    graph: Graph,
    embedder: Option<SharedEmbedder>,
    now: std::sync::RwLock<Option<String>>,
}

impl Derive {
    pub fn new(graph: Graph, embedder: Option<SharedEmbedder>) -> Self {
        Self {
            graph,
            embedder,
            now: std::sync::RwLock::new(None),
        }
    }

    /// Fix the engine clock (window rules, default `valid_from`) — for replay/benchmarks.
    pub fn with_now(self, now: impl Into<String>) -> Self {
        self.set_now(Some(now.into()));
        self
    }

    /// Set (or clear, back to wall clock) the engine clock.
    pub fn set_now(&self, now: Option<String>) {
        *self.now.write().expect("clock lock") = now;
    }

    pub fn embedder(&self) -> Option<&SharedEmbedder> {
        self.embedder.as_ref()
    }

    pub fn graph(&self) -> &Graph {
        &self.graph
    }

    fn now(&self) -> String {
        self.now
            .read()
            .expect("clock lock")
            .clone()
            .unwrap_or_else(folio_core::now_rfc3339)
    }

    fn embed(&self, text: &str) -> Result<Option<Vec<f32>>> {
        match &self.embedder {
            Some(e) => Ok(Some(e.embed_one(text)?)),
            None => Ok(None),
        }
    }

    // ----- rules -----------------------------------------------------------------------

    fn load_rules(x: &mut impl Exec, session: &str) -> Result<RuleSet> {
        let rows = x.run(
            "MATCH (r:Rule {session: $s}) RETURN r.spec_json AS spec",
            json!({"s": session}),
        )?;
        let specs = rows
            .iter()
            .filter_map(|r| r["spec"].as_str())
            .filter_map(|s| serde_json::from_str::<RuleSpec>(s).ok())
            .collect();
        RuleSet::new(specs)
    }

    pub fn rules(&self, session: &str) -> Result<Vec<RuleSpec>> {
        Ok(Self::load_rules(&mut self.graph.auto(), session)?
            .rules
            .into_values()
            .collect())
    }

    /// Add (or replace, by name) a rule and compute all its groups.
    pub fn add_rule(
        &self,
        session: &str,
        spec: RuleSpec,
        source_text: Option<&str>,
        source_event: Option<&str>,
    ) -> Result<Report> {
        spec.validate().map_err(DeriveError::Invalid)?;
        // Cycle check with the new rule in place.
        let mut all = self.rules(session)?;
        all.retain(|r| r.name != spec.name);
        all.push(spec.clone());
        RuleSet::new(all)?;

        let span =
            tracing::info_span!("folio.derive.add_rule", rule = %spec.name, kind = ?spec.kind);
        let _g = span.enter();
        self.graph.write_sync(|tx| {
            let mut report = Report::default();
            let spec_json = serde_json::to_string(&spec).expect("serializable");
            let watch: Vec<String> = spec.match_.iter().map(|m| m.predicate.clone()).collect();
            let props = json!({
                "session": session, "name": spec.name, "kind": spec.kind, "spec_json": spec_json,
                "description": spec.description, "source_text": source_text, "watch": watch,
                "key_template": spec.key,
            });
            let existing = tx.run(
                "MATCH (r:Rule {session: $s, name: $n}) RETURN r.id AS id",
                json!({"s": session, "n": spec.name}),
            )?;
            let mut dirty = Dirty::new();
            let rule_id = if let Some(id) = existing.first().and_then(|r| r["id"].as_str()) {
                tx.set(Label::Rule, id, props)?;
                // Old outputs go; their dependents are marked stale and recomputed.
                let rows = tx.run(
                    "MATCH (d:Derived {session: $s, rule: $n}) RETURN d.key AS key",
                    json!({"s": session, "n": spec.name}),
                )?;
                let rs = Self::load_rules(tx, session)?;
                for r in &rows {
                    if let Some(k) = r["key"].as_str() {
                        self.mark_downstream(tx, session, k, &rs, &mut dirty, &mut report)?;
                    }
                }
                tx.run(
                    "MATCH (d:Derived {session: $s, rule: $n}) DETACH DELETE d",
                    json!({"s": session, "n": spec.name}),
                )?;
                id.to_string()
            } else {
                tx.create(Label::Rule, props)?
            };
            if let Some(ev) = source_event {
                tx.link(
                    (Label::Rule, &rule_id),
                    Rel::ExtractedFrom,
                    (Label::Event, ev),
                    json!(null),
                )?;
            }
            let rs = Self::load_rules(tx, session)?;
            let lvl = rs.level[&spec.name];
            for g in self.all_groups(tx, session, &spec)? {
                dirty.entry(lvl).or_default().insert((spec.name.clone(), g));
            }
            self.process(tx, session, &rs, dirty, &mut report)?;
            Ok(report)
        })
    }

    /// Delete a rule and every value it computed; values computed from those are marked stale
    /// and recomputed without them. `changed` lists the removed keys and the recomputed ones.
    pub fn remove_rule(&self, session: &str, name: &str) -> Result<Report> {
        let span = tracing::info_span!("folio.derive.remove_rule", rule = %name);
        let _g = span.enter();
        self.graph.write_sync(|tx| {
            let mut report = Report::default();
            let rs = Self::load_rules(tx, session)?;
            if !rs.rules.contains_key(name) {
                return Err(DeriveError::Invalid(format!("no rule named '{name}'")));
            }
            let p = json!({"s": session, "n": name});
            let rows = tx.run(
                "MATCH (d:Derived {session: $s, rule: $n}) RETURN d.key AS key",
                p.clone(),
            )?;
            let removed: Vec<String> = rows
                .iter()
                .filter_map(|r| r["key"].as_str().map(String::from))
                .collect();
            let mut dirty = Dirty::new();
            for k in &removed {
                self.mark_downstream(tx, session, k, &rs, &mut dirty, &mut report)?;
            }
            tx.run(
                "MATCH (d:Derived {session: $s, rule: $n}) DETACH DELETE d",
                p.clone(),
            )?;
            tx.run("MATCH (r:Rule {session: $s, name: $n}) DETACH DELETE r", p)?;
            // Levels change without the rule: re-bucket what is left to recompute.
            let rs = Self::load_rules(tx, session)?;
            let mut redo = Dirty::new();
            for (rule, grp) in dirty.into_values().flatten() {
                if let Some(l) = rs.level.get(&rule) {
                    redo.entry(*l).or_default().insert((rule, grp));
                }
            }
            self.process(tx, session, &rs, redo, &mut report)?;
            let mut changed = removed;
            changed.append(&mut report.changed);
            report.changed = changed;
            Ok(report)
        })
    }

    /// Every group a rule currently has: from its facts/inputs plus its existing outputs.
    fn all_groups(
        &self,
        x: &mut impl Exec,
        session: &str,
        spec: &RuleSpec,
    ) -> Result<BTreeSet<String>> {
        let mut out = BTreeSet::new();
        if spec.is_aggregate() {
            let c = compile(spec, session, None, &self.now());
            for r in x.run(&c.cypher, c.params)? {
                if let Some(g) = r["grp"].as_str() {
                    out.insert(g.to_string());
                }
            }
        } else if !spec.template().has_slot {
            out.insert(String::new());
        } else {
            for i in &spec.inputs {
                let t = Template::parse(i).expect("validated");
                if !t.has_slot {
                    continue;
                }
                let rows = x.run(
                    "MATCH (d:Derived {session: $s}) WHERE d.key STARTS WITH $pre AND d.key ENDS WITH $suf RETURN d.key AS key",
                    json!({"s": session, "pre": t.pre, "suf": t.suf}),
                )?;
                out.extend(rows.iter().filter_map(|r| t.group_of(r["key"].as_str()?)));
            }
        }
        let rows = x.run(
            "MATCH (d:Derived {session: $s, rule: $n}) RETURN d.grp AS grp",
            json!({"s": session, "n": spec.name}),
        )?;
        out.extend(
            rows.iter()
                .filter_map(|r| r["grp"].as_str().map(String::from)),
        );
        Ok(out)
    }

    // ----- facts -----------------------------------------------------------------------

    /// Write facts (assert/retract) in one transaction and incrementally recompute.
    pub fn apply(&self, session: &str, ops: &[FactOp]) -> Result<Report> {
        // Embeddings are computed before the transaction (it may be retried).
        let mut vecs = Vec::new();
        for op in ops {
            vecs.push(match op {
                FactOp::Assert(f) => self.embed(&fact_text(f))?,
                FactOp::Retract(_) => None,
            });
        }
        let span = tracing::info_span!(
            "folio.derive.recompute",
            facts = ops.len(),
            rules_evaluated = tracing::field::Empty,
            recomputed = tracing::field::Empty,
            stale_marked = tracing::field::Empty,
            depth = tracing::field::Empty
        );
        let _g = span.enter();
        let report = self
            .graph
            .write_sync(|tx| self.apply_in(tx, session, ops, &vecs))?;
        span.record("rules_evaluated", report.rules_evaluated);
        span.record("recomputed", report.recomputed);
        span.record("stale_marked", report.stale_marked);
        span.record("depth", report.depth);
        Ok(report)
    }

    fn apply_in(
        &self,
        tx: &mut Tx,
        session: &str,
        ops: &[FactOp],
        vecs: &[Option<Vec<f32>>],
    ) -> Result<Report> {
        let mut report = Report::default();
        // (predicate, subject, object) touched.
        let mut seeds: BTreeSet<(String, String, Option<String>)> = BTreeSet::new();
        let now = self.now();
        for (op, vec) in ops.iter().zip(vecs) {
            match op {
                FactOp::Assert(f) => {
                    let vf = f.valid_from.clone().unwrap_or_else(|| now.clone());
                    let olds = active_matches(
                        tx,
                        session,
                        &f.subject,
                        &f.predicate,
                        if f.functional {
                            None
                        } else {
                            Some(f.object.as_deref())
                        },
                        // A multi-valued fact without an object is identified by its amount, so two
                        // different payments to the same payee add up instead of replacing each other.
                        if !f.functional && f.object.is_none() { f.value_num } else { None },
                    )?;
                    let mut props = json!({
                        "session": session, "subject": f.subject, "predicate": f.predicate,
                        "object": f.object, "value_num": f.value_num, "entity_type": f.entity_type,
                        "valid_from": vf, "recorded_at": now, "confidence": f.confidence.unwrap_or(1.0),
                        "active": true, "negated": false, "functional": f.functional,
                        "source": f.source, "text": fact_text(f),
                    });
                    if let Some(v) = vec {
                        props["embedding"] = json!(v);
                    }
                    let id = tx.create(Label::Fact, props)?;
                    self.supersede(tx, &id, &olds, &vf, &mut report)?;
                    link_source(tx, &id, f.source.as_deref())?;
                    seeds.insert((f.predicate.clone(), f.subject.clone(), f.object.clone()));
                    for (_, o) in olds {
                        seeds.insert((f.predicate.clone(), f.subject.clone(), o));
                    }
                    report.facts.push(id);
                }
                FactOp::Retract(r) => {
                    let olds = active_matches(
                        tx,
                        session,
                        &r.subject,
                        &r.predicate,
                        r.object.as_ref().map(|o| Some(o.as_str())),
                        None,
                    )?;
                    if olds.is_empty() {
                        continue;
                    }
                    let vf = r.valid_from.clone().unwrap_or_else(|| now.clone());
                    let text = format!(
                        "{} no longer {} {}",
                        r.subject,
                        r.predicate,
                        r.object.as_deref().unwrap_or("")
                    );
                    let id = tx.create(
                        Label::Fact,
                        json!({
                            "session": session, "subject": r.subject, "predicate": r.predicate,
                            "object": r.object, "valid_from": vf, "recorded_at": now,
                            "active": false, "negated": true, "source": r.source, "text": text.trim(),
                        }),
                    )?;
                    self.supersede(tx, &id, &olds, &vf, &mut report)?;
                    link_source(tx, &id, r.source.as_deref())?;
                    for (_, o) in olds {
                        seeds.insert((r.predicate.clone(), r.subject.clone(), o));
                    }
                    report.facts.push(id);
                }
            }
        }

        let rs = Self::load_rules(tx, session)?;
        let mut dirty = Dirty::new();
        for (pred, subj, obj) in &seeds {
            for r in rs.rules.values().filter(|r| r.is_aggregate()) {
                if r.match_.as_ref().is_some_and(|m| &m.predicate == pred) {
                    let g = match r.group_by {
                        GroupBy::Subject => Some(subj.clone()),
                        GroupBy::Object => obj.clone(),
                        GroupBy::None => Some(String::new()),
                    };
                    if let Some(g) = g {
                        dirty.entry(0).or_default().insert((r.name.clone(), g));
                    }
                }
            }
        }
        // Mark the directly affected outputs and everything downstream of them stale.
        let direct: Vec<(String, String)> = dirty.values().flatten().cloned().collect();
        for (rule, g) in direct {
            let key = rs.rules[&rule].template().fill(&g);
            self.mark_downstream(tx, session, &key, &rs, &mut dirty, &mut report)?;
        }
        self.process(tx, session, &rs, dirty, &mut report)?;
        Ok(report)
    }

    fn supersede(
        &self,
        tx: &mut Tx,
        new_id: &str,
        olds: &[(String, Option<String>)],
        valid_to: &str,
        report: &mut Report,
    ) -> Result<()> {
        for (old, _) in olds {
            tx.set(
                Label::Fact,
                old,
                json!({"active": false, "valid_to": valid_to}),
            )?;
            tx.link(
                (Label::Fact, new_id),
                Rel::Supersedes,
                (Label::Fact, old),
                json!(null),
            )?;
            report.superseded += 1;
        }
        Ok(())
    }

    /// `key` and every Derived reachable over reverse `DERIVED_FROM` → stale + dirty.
    fn mark_downstream(
        &self,
        tx: &mut Tx,
        session: &str,
        key: &str,
        rs: &RuleSet,
        dirty: &mut Dirty,
        report: &mut Report,
    ) -> Result<()> {
        let p = json!({"s": session, "k": key});
        let direct = tx.run(
            "MATCH (d:Derived {session: $s, key: $k}) SET d.stale = true RETURN d.id AS id",
            p.clone(),
        )?;
        report.stale_marked += direct.len();
        let rows = tx.run(
            "MATCH (d:Derived {session: $s, key: $k})<-[:DERIVED_FROM]-+(x:Derived) \
             WITH DISTINCT x SET x.stale = true RETURN x.rule AS rule, x.grp AS grp",
            p,
        )?;
        report.stale_marked += rows.len();
        for r in rows {
            if let (Some(rule), Some(g)) = (r["rule"].as_str(), r["grp"].as_str())
                && let Some(l) = rs.level.get(rule)
            {
                dirty.entry(*l).or_default().insert((rule.into(), g.into()));
            }
        }
        Ok(())
    }

    // ----- recompute ---------------------------------------------------------------------

    fn process(
        &self,
        tx: &mut Tx,
        session: &str,
        rs: &RuleSet,
        mut dirty: Dirty,
        report: &mut Report,
    ) -> Result<()> {
        let mut evaluated = BTreeSet::new();
        while let Some((lvl, set)) = dirty.pop_first() {
            report.depth = report.depth.max(lvl + 1);
            for (rule, grp) in set {
                let Some(spec) = rs.rules.get(&rule) else {
                    continue;
                };
                evaluated.insert(rule.clone());
                report.recomputed += 1;
                let key = spec.template().fill(&grp);
                let (value, inputs) = self.evaluate(tx, session, spec, &grp)?;
                if self.write_derived(tx, session, spec, &grp, &key, value, inputs)? {
                    report.changed.push(key.clone());
                    for (dep, g) in rs.dependents(&key) {
                        let groups = match g {
                            Some(g) => vec![g],
                            None => self
                                .all_groups(tx, session, &rs.rules[&dep])?
                                .into_iter()
                                .collect(),
                        };
                        for g in groups {
                            dirty
                                .entry(rs.level[&dep])
                                .or_default()
                                .insert((dep.clone(), g));
                        }
                    }
                }
            }
        }
        report.rules_evaluated += evaluated.len();
        Ok(())
    }

    /// Current value of one rule group: `(value, input ids)`; `None` value = nothing to derive.
    fn evaluate(
        &self,
        x: &mut impl Exec,
        session: &str,
        spec: &RuleSpec,
        grp: &str,
    ) -> Result<(Option<Json>, Vec<String>)> {
        if spec.is_aggregate() {
            let c = compile(spec, session, Some(grp), &self.now());
            let rows = x.run(&c.cypher, c.params)?;
            let row = rows.into_iter().find(|r| r["grp"].as_str() == Some(grp));
            return Ok(match row {
                Some(r) => (Some(norm(&r["value"])), ids(&r["inputs"])),
                None => (None, vec![]),
            });
        }
        let mut env = HashMap::new();
        let mut inputs = Vec::new();
        for i in &spec.inputs {
            let k = Template::parse(i).expect("validated").fill(grp);
            let rows = x.run(
                "MATCH (d:Derived {session: $s, key: $k}) RETURN d.id AS id, d.value_json AS v",
                json!({"s": session, "k": k}),
            )?;
            if let Some(r) = rows.first() {
                inputs.push(r["id"].as_str().unwrap_or_default().to_string());
                let v = r["v"]
                    .as_str()
                    .and_then(|s| serde_json::from_str(s).ok())
                    .unwrap_or(Json::Null);
                env.insert(Template::var_name(i), v);
            }
        }
        if inputs.is_empty() {
            return Ok((None, vec![]));
        }
        let e =
            expr::parse(spec.expr.as_deref().unwrap_or("null")).map_err(DeriveError::Invalid)?;
        Ok((Some(norm(&e.eval(&env))), inputs))
    }

    /// Upsert a Derived node and its `DERIVED_FROM` edges. Returns whether value/inputs changed.
    #[allow(clippy::too_many_arguments)]
    fn write_derived(
        &self,
        tx: &mut Tx,
        session: &str,
        spec: &RuleSpec,
        grp: &str,
        key: &str,
        value: Option<Json>,
        mut inputs: Vec<String>,
    ) -> Result<bool> {
        inputs.sort();
        let existing = tx.run(
            "MATCH (d:Derived {session: $s, key: $k}) \
             RETURN d.id AS id, d.value_json AS v, [(d)-[:DERIVED_FROM]->(x) | x.id] AS inputs",
            json!({"s": session, "k": key}),
        )?;
        let existing = existing.into_iter().next();
        let value = match (value, &existing) {
            (Some(v), _) => v,
            (None, Some(_)) => spec.empty_value(),
            (None, None) => return Ok(false),
        };
        let value_json = serde_json::to_string(&value).expect("json");
        let scalar = if value.is_object() || value.is_array() {
            Json::Null
        } else {
            value.clone()
        };
        let text = match &spec.description {
            Some(d) => format!("{key} = {value_json} ({d})"),
            None => format!("{key} = {value_json}"),
        };
        let now = folio_core::now_rfc3339();
        let id: (String, Vec<String>) = if let Some(ex) = existing {
            let id = ex["id"].as_str().unwrap_or_default().to_string();
            let mut old_inputs = ids(&ex["inputs"]);
            old_inputs.sort();
            if ex["v"].as_str() == Some(value_json.as_str()) && old_inputs == inputs {
                tx.set(Label::Derived, &id, json!({"stale": false}))?;
                return Ok(false);
            }
            tx.run(
                "MATCH (d:Derived {id: $id}) SET d.value_json = $vj, d.value = $v, d.computed_at = $t, \
                 d.stale = false, d.version = coalesce(d.version, 0) + 1, d.text = $text",
                json!({"id": id, "vj": value_json, "v": scalar, "t": now, "text": text}),
            )?;
            // Rewrite only the DERIVED_FROM edges that changed (inputs are sorted).
            let removed: Vec<&String> = old_inputs
                .iter()
                .filter(|x| inputs.binary_search(x).is_err())
                .collect();
            if !removed.is_empty() {
                tx.run(
                    "MATCH (d:Derived {id: $id})-[r:DERIVED_FROM]->(x) WHERE x.id IN $gone DELETE r",
                    json!({"id": id, "gone": removed}),
                )?;
            }
            let added: Vec<String> = inputs
                .iter()
                .filter(|x| old_inputs.binary_search(x).is_err())
                .cloned()
                .collect();
            (id, added)
        } else {
            let id = tx.create(
                Label::Derived,
                json!({
                    "session": session, "key": key, "rule": spec.name, "grp": grp,
                    "value_json": value_json, "value": scalar, "computed_at": now,
                    "stale": false, "version": 1, "text": text,
                }),
            )?;
            (id, inputs)
        };
        // `inputs` from here on = edges to create.
        let (id, inputs) = id;
        if let Some(v) = self.embed(&text)? {
            tx.set(Label::Derived, &id, json!({"embedding": v}))?;
        }
        let input_label = if spec.is_aggregate() {
            "Fact"
        } else {
            "Derived"
        };
        tx.run(
            &format!(
                "MATCH (d:Derived {{id: $id}}) UNWIND $ids AS i MATCH (x:{input_label} {{id: i}}) \
                 CREATE (d)-[:DERIVED_FROM]->(x)"
            ),
            json!({"id": id, "ids": inputs}),
        )?;
        tx.run(
            "MATCH (d:Derived {id: $id}) MATCH (r:Rule {session: $s, name: $n}) MERGE (d)-[:COMPUTED_BY]->(r)",
            json!({"id": id, "s": session, "n": spec.name}),
        )?;
        Ok(true)
    }

    /// Recompute every group of the rules selected by `pick` (e.g. window rules as time moves).
    pub fn recompute(&self, session: &str, pick: impl Fn(&RuleSpec) -> bool) -> Result<Report> {
        let span = tracing::info_span!("folio.derive.recompute", full = true);
        let _g = span.enter();
        self.graph.write_sync(|tx| {
            let mut report = Report::default();
            let rs = Self::load_rules(tx, session)?;
            let mut dirty = Dirty::new();
            for r in rs.rules.values().filter(|r| pick(r)) {
                for g in self.all_groups(tx, session, r)? {
                    dirty
                        .entry(rs.level[&r.name])
                        .or_default()
                        .insert((r.name.clone(), g));
                }
            }
            self.process(tx, session, &rs, dirty, &mut report)?;
            Ok(report)
        })
    }

    // ----- reads -----------------------------------------------------------------------

    /// Current value of a derived key.
    pub fn get(&self, session: &str, key: &str) -> Result<Option<Json>> {
        let rows = self.graph.query_sync(
            "MATCH (d:Derived {session: $s, key: $k}) RETURN d.value_json AS v",
            json!({"s": session, "k": key}),
        )?;
        Ok(rows
            .first()
            .and_then(|r| r["v"].as_str())
            .and_then(|s| serde_json::from_str(s).ok()))
    }

    /// All derived values of a session: `{key, value, rule, stale, version}`.
    pub fn list(&self, session: &str) -> Result<Vec<Json>> {
        let rows = self.graph.query_sync(
            "MATCH (d:Derived {session: $s}) RETURN d.key AS key, d.value_json AS v, d.rule AS rule, \
             d.stale AS stale, d.version AS version ORDER BY key",
            json!({"s": session}),
        )?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let v: Json = r["v"].as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or(Json::Null);
                json!({"key": r["key"], "value": v, "rule": r["rule"], "stale": r["stale"], "version": r["version"]})
            })
            .collect())
    }

    /// Derivation tree of `key`: value, rule, and inputs recursively down to facts and their
    /// source events.
    pub fn explain(&self, session: &str, key: &str) -> Result<Option<Json>> {
        self.explain_at(session, key, 0)
    }

    fn explain_at(&self, session: &str, key: &str, depth: usize) -> Result<Option<Json>> {
        let rows = self.graph.query_sync(
            "MATCH (d:Derived {session: $s, key: $k}) OPTIONAL MATCH (d)-[:COMPUTED_BY]->(r:Rule) \
             RETURN d AS d, r.spec_json AS spec, r.source_text AS source_text",
            json!({"s": session, "k": key}),
        )?;
        let Some(row) = rows.into_iter().next() else {
            return Ok(None);
        };
        let d = &row["d"];
        let value: Json = d["value_json"]
            .as_str()
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or(Json::Null);
        let rule: Json = row["spec"]
            .as_str()
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or(Json::Null);
        let mut inputs = Vec::new();
        let ins = self.graph.query_sync(
            "MATCH (d:Derived {session: $s, key: $k})-[:DERIVED_FROM]->(x) \
             OPTIONAL MATCH (x)-[:EXTRACTED_FROM]->(e) \
             RETURN x AS x, coalesce(e.ext_id, e.id) AS eid, e.text AS etext, e.occurred_at AS eat ORDER BY x.id",
            json!({"s": session, "k": key}),
        )?;
        for r in ins {
            let x = &r["x"];
            let is_derived = x["_labels"]
                .as_array()
                .is_some_and(|l| l.iter().any(|l| l == "Derived"));
            if is_derived {
                let k = x["key"].as_str().unwrap_or_default();
                if depth < 8
                    && let Some(sub) = self.explain_at(session, k, depth + 1)?
                {
                    inputs.push(sub);
                }
            } else {
                let source = if r["eid"].is_null() {
                    Json::Null
                } else {
                    json!({"id": r["eid"], "text": r["etext"], "occurred_at": r["eat"]})
                };
                inputs.push(json!({
                    "type": "fact", "id": x["id"], "subject": x["subject"], "predicate": x["predicate"],
                    "object": x["object"], "value_num": x["value_num"], "valid_from": x["valid_from"],
                    "active": x["active"], "source": source,
                }));
            }
        }
        Ok(Some(json!({
            "type": "derived", "key": key, "value": value, "stale": d["stale"], "version": d["version"],
            "computed_at": d["computed_at"], "rule": rule, "rule_source_text": row["source_text"],
            "inputs": inputs,
        })))
    }

    /// Every derived value computed from scratch in memory, from the active facts, or with
    /// `as_of` from the facts that were valid at that time (window rules end there too).
    pub fn values_at(&self, session: &str, as_of: Option<&str>) -> Result<BTreeMap<String, Json>> {
        let mut g = self.graph.auto();
        let rs = Self::load_rules(&mut g, session)?;
        self.expected_values(&mut g, &rs, session, as_of)
    }

    fn expected_values(
        &self,
        g: &mut impl Exec,
        rs: &RuleSet,
        session: &str,
        as_of: Option<&str>,
    ) -> Result<BTreeMap<String, Json>> {
        let now = as_of.map(String::from).unwrap_or_else(|| self.now());
        let mut order: Vec<&RuleSpec> = rs.rules.values().collect();
        order.sort_by_key(|r| (rs.level[&r.name], r.name.clone()));
        let mut expected: BTreeMap<String, Json> = BTreeMap::new();
        for spec in order {
            if spec.is_aggregate() {
                let c = compile_at(spec, session, None, &now, as_of);
                for r in g.run(&c.cypher, c.params)? {
                    if let Some(grp) = r["grp"].as_str() {
                        expected.insert(spec.template().fill(grp), norm(&r["value"]));
                    }
                }
                continue;
            }
            let t = spec.template();
            let mut groups = BTreeSet::new();
            if !t.has_slot {
                groups.insert(String::new());
            }
            for i in &spec.inputs {
                let it = Template::parse(i).expect("validated");
                if it.has_slot {
                    groups.extend(expected.keys().filter_map(|k| it.group_of(k)));
                }
            }
            let e = expr::parse(spec.expr.as_deref().unwrap_or("null"))
                .map_err(DeriveError::Invalid)?;
            for grp in groups {
                let mut env = HashMap::new();
                for i in &spec.inputs {
                    let k = Template::parse(i).expect("validated").fill(&grp);
                    if let Some(v) = expected.get(&k) {
                        env.insert(Template::var_name(i), v.clone());
                    }
                }
                if !env.is_empty() {
                    expected.insert(t.fill(&grp), norm(&e.eval(&env)));
                }
            }
        }
        Ok(expected)
    }

    /// Recompute everything from scratch in memory and compare with the stored derived values.
    pub fn verify(&self, session: &str) -> Result<Vec<Mismatch>> {
        let mut g = self.graph.auto();
        let rs = Self::load_rules(&mut g, session)?;
        let expected = self.expected_values(&mut g, &rs, session, None)?;
        let stored = g.run(
            "MATCH (d:Derived {session: $s}) RETURN d.key AS key, d.value_json AS v, d.rule AS rule, d.stale AS stale",
            json!({"s": session}),
        )?;
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        for r in stored {
            let key = r["key"].as_str().unwrap_or_default().to_string();
            let v: Json = r["v"]
                .as_str()
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or(Json::Null);
            let empty = r["rule"]
                .as_str()
                .and_then(|n| rs.rules.get(n))
                .map(|s| s.empty_value())
                .unwrap_or(Json::Null);
            let exp = expected.get(&key).cloned().unwrap_or(empty);
            let stale = r["stale"].as_bool().unwrap_or(false);
            if !same(&v, &exp) || stale {
                out.push(Mismatch {
                    key: key.clone(),
                    stored: v,
                    expected: exp,
                    stale,
                });
            }
            seen.insert(key);
        }
        for (k, v) in expected {
            if !seen.contains(&k) {
                out.push(Mismatch {
                    key: k,
                    stored: Json::Null,
                    expected: v,
                    stale: false,
                });
            }
        }
        Ok(out)
    }
}

fn fact_text(f: &NewFact) -> String {
    let val = match (&f.object, f.value_num) {
        (Some(o), Some(n)) => format!("{o} ({n})"),
        (Some(o), None) => o.clone(),
        (None, Some(n)) => n.to_string(),
        (None, None) => String::new(),
    };
    format!("{} {} {}", f.subject, f.predicate.replace('_', " "), val)
        .trim()
        .to_string()
}

/// Active facts on `(subject, predicate)`; `object`: `None` = any, `Some(o)` = exactly `o`
/// (`Some(None)` = no object). Returns `(id, object)`.
fn active_matches(
    tx: &mut Tx,
    session: &str,
    subject: &str,
    predicate: &str,
    object: Option<Option<&str>>,
    value_num: Option<f64>,
) -> Result<Vec<(String, Option<String>)>> {
    let (filter, obj) = match object {
        None => ("", Json::Null),
        Some(None) => (" AND f.object IS NULL", Json::Null),
        Some(Some(o)) => (" AND f.object = $o", json!(o)),
    };
    let vfilter = if value_num.is_some() { " AND f.value_num = $v" } else { "" };
    let rows = tx.run(
        &format!(
            "MATCH (f:Fact {{session: $s, subject: $subj, predicate: $p}}) \
             WHERE f.active = true{filter}{vfilter} RETURN f.id AS id, f.object AS o"
        ),
        json!({"s": session, "subj": subject, "p": predicate, "o": obj, "v": value_num}),
    )?;
    Ok(rows
        .into_iter()
        .map(|r| {
            (
                r["id"].as_str().unwrap_or_default().to_string(),
                r["o"].as_str().map(String::from),
            )
        })
        .collect())
}

fn link_source(tx: &mut Tx, fact: &str, source: Option<&str>) -> Result<()> {
    if let Some(src) = source {
        let label = if src.starts_with("art_") {
            Label::Artifact
        } else {
            Label::Event
        };
        tx.link(
            (Label::Fact, fact),
            Rel::ExtractedFrom,
            (label, src),
            json!(null),
        )?;
    }
    Ok(())
}

fn ids(v: &Json) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

/// Canonical numeric form so stored `value_json` is stable (3.0 → 3).
fn norm(v: &Json) -> Json {
    match v.as_f64() {
        Some(f) if v.is_number() => num(f),
        _ => v.clone(),
    }
}

fn same(a: &Json, b: &Json) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => (x - y).abs() < 1e-9,
        _ => a == b,
    }
}
