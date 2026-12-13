//! Background jobs: every long action on the website (ingest, ask, agent run/resume, demo,
//! recompute, verify, corpus load) runs as a job with status, progress, logs and cancel. Job
//! changes are published on the live event bus as `job` events.

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::sync::{Arc, Mutex};

use folio_agents::Bus;
use serde::Serialize;
use serde_json::{Value as Json, json};
use tokio::task::AbortHandle;

const MAX_LOGS: usize = 400;
const MAX_JOBS: usize = 200;

#[derive(Debug, Clone, Serialize)]
pub struct JobView {
    pub id: String,
    pub kind: String,
    pub session: Option<String>,
    pub title: String,
    /// `running` | `done` | `failed` | `cancelled`
    pub status: String,
    pub created_at: String,
    pub finished_at: Option<String>,
    pub progress: Option<Json>,
    pub logs: Vec<String>,
    pub result: Option<Json>,
    pub error: Option<String>,
}

struct Job {
    view: JobView,
    logs: VecDeque<String>,
    abort: Option<AbortHandle>,
    exclusive: bool,
}

impl Job {
    fn snapshot(&self, with_logs: bool) -> JobView {
        let mut v = self.view.clone();
        v.logs = if with_logs {
            self.logs.iter().cloned().collect()
        } else {
            self.logs.iter().rev().take(3).rev().cloned().collect()
        };
        v
    }
}

/// Job ids in start order, and the jobs.
type Table = (Vec<String>, HashMap<String, Job>);

#[derive(Clone)]
pub struct Jobs {
    inner: Arc<Mutex<Table>>,
    bus: Bus,
}

/// Handle given to a running job to report progress and log lines.
#[derive(Clone)]
pub struct JobCtx {
    pub id: String,
    jobs: Jobs,
}

impl JobCtx {
    pub fn log(&self, line: impl Into<String>) {
        let line = line.into();
        let ev = {
            let mut g = self.jobs.lock();
            let Some(j) = g.1.get_mut(&self.id) else {
                return;
            };
            let stamped = format!("{} {line}", &folio_core::now_rfc3339()[11..19]);
            j.logs.push_back(stamped.clone());
            while j.logs.len() > MAX_LOGS {
                j.logs.pop_front();
            }
            json!({"id": self.id, "kind": j.view.kind, "session": j.view.session, "status": j.view.status,
                   "log": stamped})
        };
        self.jobs.publish(ev);
    }

    pub fn progress(&self, p: Json) {
        let ev = {
            let mut g = self.jobs.lock();
            let Some(j) = g.1.get_mut(&self.id) else {
                return;
            };
            j.view.progress = Some(p.clone());
            json!({"id": self.id, "kind": j.view.kind, "session": j.view.session, "status": j.view.status,
                   "progress": p})
        };
        self.jobs.publish(ev);
    }
}

#[derive(Debug)]
pub struct Busy(pub String);

impl Jobs {
    pub fn new(bus: Bus) -> Self {
        Self {
            inner: Arc::new(Mutex::new((Vec::new(), HashMap::new()))),
            bus,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Table> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn publish(&self, data: Json) {
        let session = data.get("session").cloned().unwrap_or(Json::Null);
        let _ = self
            .bus
            .send(json!({"kind": "job", "session": session, "data": data,
                                     "at": folio_core::now_rfc3339()}));
    }

    /// Start `f` as a job. `exclusive` jobs (the demo) run alone. `per_session` refuses a second
    /// running job of the same kind on the same session.
    pub fn spawn<F, Fut>(
        &self,
        kind: &str,
        session: Option<&str>,
        title: impl Into<String>,
        exclusive: bool,
        per_session: bool,
        f: F,
    ) -> Result<JobView, Busy>
    where
        F: FnOnce(JobCtx) -> Fut,
        Fut: Future<Output = Result<Json, String>> + Send + 'static,
    {
        let id = folio_core::new_id("job");
        let title = title.into();
        {
            let mut g = self.lock();
            let running: Vec<&Job> =
                g.1.values()
                    .filter(|j| j.view.status == "running")
                    .collect();
            if let Some(x) = running.iter().find(|j| j.exclusive) {
                return Err(Busy(format!(
                    "'{}' is running; wait for it to finish or cancel it",
                    x.view.title
                )));
            }
            if exclusive && !running.is_empty() {
                return Err(Busy(format!(
                    "{} other job(s) are running; wait for them or cancel them first",
                    running.len()
                )));
            }
            if per_session
                && let Some(x) = running
                    .iter()
                    .find(|j| j.view.kind == kind && j.view.session.as_deref() == session)
            {
                return Err(Busy(format!(
                    "'{}' is already running on this session",
                    x.view.title
                )));
            }
            let view = JobView {
                id: id.clone(),
                kind: kind.into(),
                session: session.map(String::from),
                title,
                status: "running".into(),
                created_at: folio_core::now_rfc3339(),
                finished_at: None,
                progress: None,
                logs: Vec::new(),
                result: None,
                error: None,
            };
            g.0.push(id.clone());
            g.1.insert(
                id.clone(),
                Job {
                    view,
                    logs: VecDeque::new(),
                    abort: None,
                    exclusive,
                },
            );
            // Forget the oldest finished jobs.
            while g.0.len() > MAX_JOBS {
                let old = g.0.remove(0);
                if g.1.get(&old).is_some_and(|j| j.view.status == "running") {
                    g.0.push(old);
                    break;
                }
                g.1.remove(&old);
            }
        }
        let ctx = JobCtx {
            id: id.clone(),
            jobs: self.clone(),
        };
        let fut = f(ctx);
        let jobs = self.clone();
        let jid = id.clone();
        let handle = tokio::spawn(async move {
            let res = fut.await;
            jobs.finish(&jid, res);
        });
        let snap = {
            let mut g = self.lock();
            if let Some(j) = g.1.get_mut(&id) {
                j.abort = Some(handle.abort_handle());
            }
            g.1.get(&id).map(|j| j.snapshot(false))
        };
        let snap = snap.expect("job just inserted");
        self.publish(json!(snap));
        Ok(snap)
    }

    fn finish(&self, id: &str, res: Result<Json, String>) {
        let ev = {
            let mut g = self.lock();
            let Some(j) = g.1.get_mut(id) else { return };
            if j.view.status != "running" {
                return;
            }
            j.view.finished_at = Some(folio_core::now_rfc3339());
            match res {
                Ok(v) => {
                    j.view.status = "done".into();
                    j.view.result = Some(v);
                }
                Err(e) => {
                    j.view.status = "failed".into();
                    j.logs.push_back(format!("error: {e}"));
                    j.view.error = Some(e);
                }
            }
            j.abort = None;
            json!(j.snapshot(false))
        };
        self.publish(ev);
    }

    /// Cancel a running job. Returns the job as it is now.
    pub fn cancel(&self, id: &str) -> Option<JobView> {
        let (snap, ev) = {
            let mut g = self.lock();
            let j = g.1.get_mut(id)?;
            if j.view.status == "running" {
                if let Some(a) = j.abort.take() {
                    a.abort();
                }
                j.view.status = "cancelled".into();
                j.view.finished_at = Some(folio_core::now_rfc3339());
                j.logs.push_back("cancelled".into());
            }
            let s = j.snapshot(true);
            (s.clone(), json!(j.snapshot(false)))
        };
        self.publish(ev);
        Some(snap)
    }

    /// Running job of `kind` on `session`.
    pub fn running(&self, kind: &str, session: &str) -> Option<String> {
        let g = self.lock();
        g.1.values()
            .find(|j| {
                j.view.status == "running"
                    && j.view.kind == kind
                    && j.view.session.as_deref() == Some(session)
            })
            .map(|j| j.view.id.clone())
    }

    pub fn list(&self) -> Vec<JobView> {
        let g = self.lock();
        g.0.iter()
            .rev()
            .filter_map(|id| g.1.get(id).map(|j| j.snapshot(false)))
            .collect()
    }

    pub fn get(&self, id: &str) -> Option<JobView> {
        self.lock().1.get(id).map(|j| j.snapshot(true))
    }
}
