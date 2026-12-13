//! Node labels and relationship types (SPEC §6). Labels and types are only ever spliced into
//! Cypher from these enums, never from user input.

macro_rules! names {
    ($(#[$m:meta])* $ty:ident { $($v:ident => $s:literal),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
        pub enum $ty { $($v),+ }
        impl $ty {
            pub const ALL: &'static [$ty] = &[$($ty::$v),+];
            pub fn as_str(self) -> &'static str { match self { $($ty::$v => $s),+ } }
            pub fn parse(s: &str) -> Option<Self> { match s { $($s => Some($ty::$v),)+ _ => None } }
        }
        impl std::fmt::Display for $ty {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(self.as_str()) }
        }
    };
}

names!(
    /// Node labels.
    Label {
        Session => "Session", Goal => "Goal", Subgoal => "Subgoal", Turn => "Turn",
        Event => "Event", Entity => "Entity", Fact => "Fact", Rule => "Rule",
        Derived => "Derived", Artifact => "Artifact", Source => "Source", Claim => "Claim",
        Evidence => "Evidence", Question => "Question", Query => "Query", Doc => "Doc",
        DeadEnd => "DeadEnd", ContextSnapshot => "ContextSnapshot", Decision => "Decision",
        Run => "Run", Strategy => "Strategy",
    }
);

names!(
    /// Relationship types.
    Rel {
        InSession => "IN_SESSION", HasGoal => "HAS_GOAL", Decomposes => "DECOMPOSES",
        Next => "NEXT", ExtractedFrom => "EXTRACTED_FROM", About => "ABOUT",
        Supersedes => "SUPERSEDES", DerivedFrom => "DERIVED_FROM", ComputedBy => "COMPUTED_BY",
        Watches => "WATCHES", SupportedBy => "SUPPORTED_BY", ContradictedBy => "CONTRADICTED_BY",
        From => "FROM", Answers => "ANSWERS", Returned => "RETURNED", Read => "READ",
        FiledFrom => "FILED_FROM", Mentions => "MENTIONS", Produced => "PRODUCED",
        Included => "INCLUDED", SnapshotOf => "SNAPSHOT_OF", Recalled => "RECALLED",
        BasedOn => "BASED_ON", ResultOf => "RESULT_OF", Marked => "MARKED",
    }
);

impl Label {
    /// Short id prefix, e.g. `fact_…`.
    pub fn id_prefix(self) -> &'static str {
        match self {
            Label::Session => "ses",
            Label::Goal => "goal",
            Label::Subgoal => "sub",
            Label::Turn => "turn",
            Label::Event => "evt",
            Label::Entity => "ent",
            Label::Fact => "fact",
            Label::Rule => "rule",
            Label::Derived => "der",
            Label::Artifact => "art",
            Label::Source => "src",
            Label::Claim => "clm",
            Label::Evidence => "evd",
            Label::Question => "q",
            Label::Query => "qry",
            Label::Doc => "doc",
            Label::DeadEnd => "dead",
            Label::ContextSnapshot => "snap",
            Label::Decision => "dec",
            Label::Run => "run",
            Label::Strategy => "strat",
        }
    }

    /// Labels with a `text` + `embedding` pair and vector/full-text indexes.
    pub const SEARCHABLE: &'static [Label] = &[
        Label::Fact,
        Label::Derived,
        Label::Artifact,
        Label::Claim,
        Label::Doc,
        Label::Event,
        Label::Entity,
        Label::Query,
    ];

    pub fn is_searchable(self) -> bool {
        Self::SEARCHABLE.contains(&self)
    }

    /// snake_case form used in index names (`context_snapshot`).
    pub fn snake(self) -> String {
        let mut out = String::new();
        for (i, c) in self.as_str().chars().enumerate() {
            if c.is_ascii_uppercase() && i > 0 {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        }
        out
    }

    pub fn vector_index(self) -> String {
        format!("{}_vec", self.snake())
    }

    pub fn fulltext_index(self) -> String {
        format!("{}_ft", self.snake())
    }
}
