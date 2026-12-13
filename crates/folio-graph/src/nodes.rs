//! Typed node/edge operations, usable inside a transaction (`Tx`) or as autocommit
//! statements (`graph.auto()`). Labels and relationship types come only from the enums.

use serde_json::{Value as Json, json};

use crate::schema::{Label, Rel};
use crate::store::{Graph, Row, Tx};
use crate::{GraphError, Result};

/// Something that can run a parameterized statement.
pub trait Exec {
    fn run(&mut self, cypher: &str, p: Json) -> Result<Vec<Row>>;

    /// Create a node. Fills `id` (label-prefixed) and `created_at` when absent. If the props
    /// carry `session` and that Session exists, also links `IN_SESSION`. Returns the id.
    fn create(&mut self, label: Label, mut props: Json) -> Result<String> {
        let obj = props
            .as_object_mut()
            .ok_or_else(|| GraphError::Invalid("node props must be an object".into()))?;
        let id = match obj.get("id").and_then(Json::as_str) {
            Some(id) => id.to_string(),
            None => {
                let id = folio_core::new_id(label.id_prefix());
                obj.insert("id".into(), Json::String(id.clone()));
                id
            }
        };
        obj.entry("created_at")
            .or_insert_with(|| Json::String(folio_core::now_rfc3339()));
        let session = obj.get("session").cloned().unwrap_or(Json::Null);
        let cypher = if label != Label::Session && !session.is_null() {
            format!(
                "CREATE (n:{label}) SET n = $p WITH n \
                 OPTIONAL MATCH (s:Session {{id: $session}}) \
                 FOREACH (_ IN CASE WHEN s IS NULL THEN [] ELSE [1] END | CREATE (n)-[:IN_SESSION]->(s))"
            )
        } else {
            format!("CREATE (n:{label}) SET n = $p")
        };
        self.run(&cypher, json!({"p": props, "session": session}))?;
        Ok(id)
    }

    /// A node's properties (without `embedding`), or `None`.
    fn get(&mut self, label: Label, id: &str) -> Result<Option<Row>> {
        let rows = self.run(
            &format!("MATCH (n:{label} {{id: $id}}) RETURN n"),
            json!({"id": id}),
        )?;
        Ok(rows
            .into_iter()
            .next()
            .and_then(|mut r| match r.remove("n") {
                Some(Json::Object(o)) => Some(o),
                _ => None,
            }))
    }

    /// Merge `props` into an existing node.
    fn set(&mut self, label: Label, id: &str, props: Json) -> Result<()> {
        self.run(
            &format!("MATCH (n:{label} {{id: $id}}) SET n += $p"),
            json!({"id": id, "p": props}),
        )?;
        Ok(())
    }

    /// Create a relationship between two existing nodes (no-op if either is missing).
    fn link(
        &mut self,
        from: (Label, &str),
        rel: Rel,
        to: (Label, &str),
        props: Json,
    ) -> Result<()> {
        let (fl, tl) = (from.0, to.0);
        self.run(
            &format!(
                "MATCH (a:{fl} {{id: $a}}) MATCH (b:{tl} {{id: $b}}) CREATE (a)-[r:{rel}]->(b) SET r = $p"
            ),
            json!({"a": from.1, "b": to.1, "p": if props.is_null() { json!({}) } else { props }}),
        )?;
        Ok(())
    }

    /// Like [`Exec::link`] but idempotent (MERGE on the edge, props overwritten).
    fn merge_link(
        &mut self,
        from: (Label, &str),
        rel: Rel,
        to: (Label, &str),
        props: Json,
    ) -> Result<()> {
        let (fl, tl) = (from.0, to.0);
        self.run(
            &format!(
                "MATCH (a:{fl} {{id: $a}}) MATCH (b:{tl} {{id: $b}}) MERGE (a)-[r:{rel}]->(b) SET r += $p"
            ),
            json!({"a": from.1, "b": to.1, "p": if props.is_null() { json!({}) } else { props }}),
        )?;
        Ok(())
    }

    fn count(&mut self, label: Label) -> Result<i64> {
        let rows = self.run(
            &format!("MATCH (n:{label}) RETURN count(n) AS c"),
            json!({}),
        )?;
        Ok(rows.first().and_then(|r| r["c"].as_i64()).unwrap_or(0))
    }
}

impl Exec for Tx<'_> {
    fn run(&mut self, cypher: &str, p: Json) -> Result<Vec<Row>> {
        Tx::run(self, cypher, p)
    }
}

/// Autocommit executor over a [`Graph`]; get one with [`Graph::auto`].
pub struct Auto<'a>(&'a Graph);

impl Exec for Auto<'_> {
    fn run(&mut self, cypher: &str, p: Json) -> Result<Vec<Row>> {
        self.0.query_sync(cypher, p)
    }
}

impl Graph {
    /// Autocommit executor: `graph.auto().create(Label::Fact, props)?`.
    pub fn auto(&self) -> Auto<'_> {
        Auto(self)
    }
}
