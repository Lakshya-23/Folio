// 002 — strategy selector stats and agent decisions.
CREATE CONSTRAINT strategy_id IF NOT EXISTS FOR (n:Strategy) REQUIRE n.id IS UNIQUE;
CREATE INDEX strategy_model IF NOT EXISTS FOR (n:Strategy) ON (n.model, n.name);
CREATE INDEX decision_session IF NOT EXISTS FOR (n:Decision) ON (n.session);
CREATE INDEX subgoal_session IF NOT EXISTS FOR (n:Subgoal) ON (n.session);
