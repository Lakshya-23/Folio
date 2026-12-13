// 001 — initial Folio schema. Applied once, recorded as (:Migration {version: 1}).
// {{DIMS}} is replaced with the configured embedding dimension at apply time.
// Every session-scoped node also carries a `session` property (filter key for search).

// Unique ids
CREATE CONSTRAINT session_id IF NOT EXISTS FOR (n:Session) REQUIRE n.id IS UNIQUE;
CREATE CONSTRAINT goal_id IF NOT EXISTS FOR (n:Goal) REQUIRE n.id IS UNIQUE;
CREATE CONSTRAINT subgoal_id IF NOT EXISTS FOR (n:Subgoal) REQUIRE n.id IS UNIQUE;
CREATE CONSTRAINT turn_id IF NOT EXISTS FOR (n:Turn) REQUIRE n.id IS UNIQUE;
CREATE CONSTRAINT event_id IF NOT EXISTS FOR (n:Event) REQUIRE n.id IS UNIQUE;
CREATE CONSTRAINT entity_id IF NOT EXISTS FOR (n:Entity) REQUIRE n.id IS UNIQUE;
CREATE CONSTRAINT fact_id IF NOT EXISTS FOR (n:Fact) REQUIRE n.id IS UNIQUE;
CREATE CONSTRAINT rule_id IF NOT EXISTS FOR (n:Rule) REQUIRE n.id IS UNIQUE;
CREATE CONSTRAINT derived_id IF NOT EXISTS FOR (n:Derived) REQUIRE n.id IS UNIQUE;
CREATE CONSTRAINT artifact_id IF NOT EXISTS FOR (n:Artifact) REQUIRE n.id IS UNIQUE;
CREATE CONSTRAINT source_id IF NOT EXISTS FOR (n:Source) REQUIRE n.id IS UNIQUE;
CREATE CONSTRAINT claim_id IF NOT EXISTS FOR (n:Claim) REQUIRE n.id IS UNIQUE;
CREATE CONSTRAINT evidence_id IF NOT EXISTS FOR (n:Evidence) REQUIRE n.id IS UNIQUE;
CREATE CONSTRAINT question_id IF NOT EXISTS FOR (n:Question) REQUIRE n.id IS UNIQUE;
CREATE CONSTRAINT query_id IF NOT EXISTS FOR (n:Query) REQUIRE n.id IS UNIQUE;
CREATE CONSTRAINT doc_id IF NOT EXISTS FOR (n:Doc) REQUIRE n.id IS UNIQUE;
CREATE CONSTRAINT dead_end_id IF NOT EXISTS FOR (n:DeadEnd) REQUIRE n.id IS UNIQUE;
CREATE CONSTRAINT context_snapshot_id IF NOT EXISTS FOR (n:ContextSnapshot) REQUIRE n.id IS UNIQUE;
CREATE CONSTRAINT decision_id IF NOT EXISTS FOR (n:Decision) REQUIRE n.id IS UNIQUE;
CREATE CONSTRAINT run_id IF NOT EXISTS FOR (n:Run) REQUIRE n.id IS UNIQUE;
CREATE CONSTRAINT migration_version IF NOT EXISTS FOR (n:Migration) REQUIRE n.version IS UNIQUE;

// Lookup indexes
CREATE INDEX fact_subject_predicate IF NOT EXISTS FOR (n:Fact) ON (n.subject, n.predicate);
CREATE INDEX fact_predicate IF NOT EXISTS FOR (n:Fact) ON (n.predicate);
CREATE INDEX derived_key IF NOT EXISTS FOR (n:Derived) ON (n.key);
CREATE INDEX entity_name IF NOT EXISTS FOR (n:Entity) ON (n.name);
CREATE INDEX query_normalized IF NOT EXISTS FOR (n:Query) ON (n.normalized);
CREATE INDEX event_session IF NOT EXISTS FOR (n:Event) ON (n.session);
CREATE INDEX fact_session IF NOT EXISTS FOR (n:Fact) ON (n.session);
CREATE INDEX derived_session IF NOT EXISTS FOR (n:Derived) ON (n.session);
CREATE INDEX rule_session IF NOT EXISTS FOR (n:Rule) ON (n.session);
CREATE INDEX entity_session IF NOT EXISTS FOR (n:Entity) ON (n.session);
CREATE INDEX turn_session IF NOT EXISTS FOR (n:Turn) ON (n.session);
CREATE INDEX artifact_session IF NOT EXISTS FOR (n:Artifact) ON (n.session);
CREATE INDEX claim_session IF NOT EXISTS FOR (n:Claim) ON (n.session);
CREATE INDEX question_session IF NOT EXISTS FOR (n:Question) ON (n.session);

// Vector indexes (filterable by session)
CREATE VECTOR INDEX fact_vec IF NOT EXISTS FOR (n:Fact) ON (n.embedding) WITH [n.session] OPTIONS {indexConfig: {`vector.dimensions`: {{DIMS}}, `vector.similarity_function`: 'cosine'}};
CREATE VECTOR INDEX derived_vec IF NOT EXISTS FOR (n:Derived) ON (n.embedding) WITH [n.session] OPTIONS {indexConfig: {`vector.dimensions`: {{DIMS}}, `vector.similarity_function`: 'cosine'}};
CREATE VECTOR INDEX artifact_vec IF NOT EXISTS FOR (n:Artifact) ON (n.embedding) WITH [n.session] OPTIONS {indexConfig: {`vector.dimensions`: {{DIMS}}, `vector.similarity_function`: 'cosine'}};
CREATE VECTOR INDEX claim_vec IF NOT EXISTS FOR (n:Claim) ON (n.embedding) WITH [n.session] OPTIONS {indexConfig: {`vector.dimensions`: {{DIMS}}, `vector.similarity_function`: 'cosine'}};
CREATE VECTOR INDEX doc_vec IF NOT EXISTS FOR (n:Doc) ON (n.embedding) WITH [n.session] OPTIONS {indexConfig: {`vector.dimensions`: {{DIMS}}, `vector.similarity_function`: 'cosine'}};
CREATE VECTOR INDEX event_vec IF NOT EXISTS FOR (n:Event) ON (n.embedding) WITH [n.session] OPTIONS {indexConfig: {`vector.dimensions`: {{DIMS}}, `vector.similarity_function`: 'cosine'}};
CREATE VECTOR INDEX entity_vec IF NOT EXISTS FOR (n:Entity) ON (n.embedding) WITH [n.session] OPTIONS {indexConfig: {`vector.dimensions`: {{DIMS}}, `vector.similarity_function`: 'cosine'}};
CREATE VECTOR INDEX query_vec IF NOT EXISTS FOR (n:Query) ON (n.embedding) WITH [n.session] OPTIONS {indexConfig: {`vector.dimensions`: {{DIMS}}, `vector.similarity_function`: 'cosine'}};

// Full-text indexes (every searchable node has a `text` property)
CREATE FULLTEXT INDEX fact_ft IF NOT EXISTS FOR (n:Fact) ON EACH [n.text];
CREATE FULLTEXT INDEX derived_ft IF NOT EXISTS FOR (n:Derived) ON EACH [n.text];
CREATE FULLTEXT INDEX artifact_ft IF NOT EXISTS FOR (n:Artifact) ON EACH [n.text];
CREATE FULLTEXT INDEX claim_ft IF NOT EXISTS FOR (n:Claim) ON EACH [n.text];
CREATE FULLTEXT INDEX doc_ft IF NOT EXISTS FOR (n:Doc) ON EACH [n.text];
CREATE FULLTEXT INDEX event_ft IF NOT EXISTS FOR (n:Event) ON EACH [n.text];
CREATE FULLTEXT INDEX entity_ft IF NOT EXISTS FOR (n:Entity) ON EACH [n.text];
CREATE FULLTEXT INDEX query_ft IF NOT EXISTS FOR (n:Query) ON EACH [n.text];
