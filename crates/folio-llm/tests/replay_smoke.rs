//! Smoke: a response recorded through the cache replays with no provider available.

use std::sync::Arc;

use folio_core::ReplayMode;
use folio_llm::*;

#[tokio::test]
async fn record_then_replay_offline() {
    let dir = std::env::temp_dir().join(format!("folio-replay-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let req = ChatRequest::new(vec![Message::user("hello")]);

    let mock: Arc<dyn LlmProvider> = Arc::new(MockProvider::texts(&["hi there"]));
    let rec = ReplayProvider::new(
        Ok(mock),
        "gemini/x".into(),
        ReplayMode::Record,
        vec![dir.clone()],
        dir.clone(),
        Default::default(),
    );
    assert_eq!(rec.chat(req.clone()).await.unwrap().text, "hi there");

    let offline = ReplayProvider::new(
        Err(Unavailable::MissingKey("GEMINI_API_KEY".into())),
        "gemini/x".into(),
        ReplayMode::Replay,
        vec![dir.clone()],
        dir.clone(),
        Default::default(),
    );
    let hit = offline.chat(req.clone()).await.unwrap();
    assert!(hit.cached);
    assert_eq!(hit.text, "hi there");

    let miss = offline
        .chat(ChatRequest::new(vec![Message::user("other")]))
        .await;
    assert!(matches!(miss, Err(LlmError::ReplayMiss { .. })));
    let _ = std::fs::remove_dir_all(&dir);
}
