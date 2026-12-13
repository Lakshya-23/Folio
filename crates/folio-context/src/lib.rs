//! Context management: the per-turn context compiler, content-aware folding, and recall.

pub mod compiler;
pub mod fold;
pub mod recall;

pub use compiler::{CompileInput, Compiled, Compiler, Included};
pub use fold::{Folded, Folder};
pub use recall::{Recall, RecallItem};

pub type Result<T> = folio_graph::Result<T>;

/// Relate cosine scores are rebounded to [0,1] with 0.5 = orthogonal; map to [0,1] relevance.
pub(crate) fn relevance(sim: Option<f64>) -> f64 {
    sim.map(|s| ((s - 0.5) * 2.0).clamp(0.0, 1.0))
        .unwrap_or(0.0)
}
