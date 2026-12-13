//! One process-wide rate limiter per model, shared by every role, sub-agent and job, plus a
//! broadcast of the limiter state so the website can show "rate limited, retrying in Ns".

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use folio_core::config::RateLimit;
use serde::Serialize;
use tokio::sync::broadcast;

use crate::provider::{LlmError, Result};

/// What a model's limiter is doing right now.
#[derive(Debug, Clone, Serialize)]
pub struct RateEvent {
    pub model: String,
    /// `throttle` (waiting for a local slot), `backoff` (provider said 429/5xx; retrying),
    /// `ok` (call went through), `failed` (retries exhausted).
    pub state: String,
    /// Milliseconds until the next attempt (throttle/backoff).
    pub wait_ms: u64,
    /// Unix epoch milliseconds of the next attempt.
    pub retry_at_ms: u64,
    pub attempt: u32,
    pub status: Option<u16>,
    pub message: Option<String>,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn channel() -> &'static broadcast::Sender<RateEvent> {
    static C: OnceLock<broadcast::Sender<RateEvent>> = OnceLock::new();
    C.get_or_init(|| broadcast::channel(256).0)
}

fn last_state() -> &'static Mutex<HashMap<String, RateEvent>> {
    static S: OnceLock<Mutex<HashMap<String, RateEvent>>> = OnceLock::new();
    S.get_or_init(Default::default)
}

/// Subscribe to limiter state changes.
pub fn subscribe() -> broadcast::Receiver<RateEvent> {
    channel().subscribe()
}

/// Latest state per model (for the status page).
pub fn snapshot() -> Vec<RateEvent> {
    let g = last_state().lock().unwrap_or_else(|e| e.into_inner());
    let mut v: Vec<RateEvent> = g.values().cloned().collect();
    v.sort_by(|a, b| a.model.cmp(&b.model));
    v
}

pub(crate) fn publish(
    model: &str,
    state: &str,
    wait: Duration,
    attempt: u32,
    status: Option<u16>,
    message: Option<String>,
) {
    let wait_ms = wait.as_millis() as u64;
    let ev = RateEvent {
        model: model.into(),
        state: state.into(),
        wait_ms,
        retry_at_ms: now_ms() + wait_ms,
        attempt,
        status,
        message,
    };
    last_state()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(model.into(), ev.clone());
    let _ = channel().send(ev);
}

/// Requests-per-minute spacing and a daily count. Settings are atomics so a config change
/// takes effect on the shared instance without a restart.
pub struct Limiter {
    interval_ms: AtomicU64,
    per_day: AtomicU32,
    next: tokio::sync::Mutex<Instant>,
    day_count: Mutex<(u64, u32)>,
}

impl Limiter {
    fn new(model_id: &str, rl: &RateLimit) -> Self {
        let l = Self {
            interval_ms: AtomicU64::new(0),
            per_day: AtomicU32::new(0),
            next: tokio::sync::Mutex::new(Instant::now()),
            day_count: Mutex::new((0, 0)),
        };
        l.configure(model_id, rl);
        l
    }

    pub fn configure(&self, model_id: &str, rl: &RateLimit) {
        let rpm = rl.rpm_for(model_id).max(1) as u64;
        self.interval_ms.store(60_000 / rpm, Ordering::Relaxed);
        self.per_day.store(rl.requests_per_day, Ordering::Relaxed);
    }

    pub async fn acquire(&self, model: &str) -> Result<()> {
        let per_day = self.per_day.load(Ordering::Relaxed);
        if per_day > 0 {
            let day = now_ms() / 86_400_000;
            let mut g = self.day_count.lock().unwrap_or_else(|e| e.into_inner());
            if g.0 != day {
                *g = (day, 0);
            }
            if g.1 >= per_day {
                return Err(LlmError::DailyLimit(model.into()));
            }
            g.1 += 1;
        }
        let interval = Duration::from_millis(self.interval_ms.load(Ordering::Relaxed));
        let mut next = self.next.lock().await;
        let now = Instant::now();
        if *next > now {
            let wait = *next - now;
            if wait >= Duration::from_millis(1500) {
                publish(model, "throttle", wait, 0, None, None);
            }
            tokio::time::sleep(wait).await;
        }
        *next = Instant::now().max(*next) + interval;
        Ok(())
    }
}

/// The shared limiter of `model_id`, (re)configured with `rl`.
pub fn limiter_for(model_id: &str, rl: &RateLimit) -> Arc<Limiter> {
    static REG: OnceLock<Mutex<HashMap<String, Arc<Limiter>>>> = OnceLock::new();
    let reg = REG.get_or_init(Default::default);
    let mut g = reg.lock().unwrap_or_else(|e| e.into_inner());
    let l = g
        .entry(model_id.to_string())
        .or_insert_with(|| Arc::new(Limiter::new(model_id, rl)))
        .clone();
    l.configure(model_id, rl);
    l
}
