//! OTel span exporter that appends one JSON object per span to a local file.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use opentelemetry::Value as OtelValue;
use opentelemetry_sdk::error::{OTelSdkError, OTelSdkResult};
use opentelemetry_sdk::trace::{SpanData, SpanExporter};
use serde_json::{Map, Value, json};

#[derive(Debug)]
pub struct JsonlExporter {
    file: Mutex<File>,
}

impl JsonlExporter {
    pub fn open(path: &Path) -> std::io::Result<Self> {
        if let Some(dir) = path.parent()
            && !dir.as_os_str().is_empty()
        {
            std::fs::create_dir_all(dir)?;
        }
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        Ok(Self {
            file: Mutex::new(file),
        })
    }
}

fn ms(t: SystemTime) -> f64 {
    t.duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

fn to_json(v: &OtelValue) -> Value {
    match v {
        OtelValue::Bool(b) => json!(b),
        OtelValue::I64(i) => json!(i),
        OtelValue::F64(f) => json!(f),
        OtelValue::String(s) => json!(s.as_str()),
        other => json!(other.to_string()),
    }
}

fn attrs<'a>(kvs: impl Iterator<Item = &'a opentelemetry::KeyValue>) -> Value {
    let mut m = Map::new();
    for kv in kvs {
        m.insert(kv.key.as_str().to_string(), to_json(&kv.value));
    }
    Value::Object(m)
}

pub fn span_json(s: &SpanData) -> Value {
    let parent = s.parent_span_id.to_string();
    json!({
        "trace_id": s.span_context.trace_id().to_string(),
        "span_id": s.span_context.span_id().to_string(),
        "parent_span_id": if parent == "0000000000000000" { Value::Null } else { json!(parent) },
        "name": s.name,
        "start_ms": ms(s.start_time),
        "duration_ms": ms(s.end_time) - ms(s.start_time),
        "status": format!("{:?}", s.status),
        "attributes": attrs(s.attributes.iter()),
        "events": s.events.iter().map(|e| json!({
            "name": e.name,
            "time_ms": ms(e.timestamp),
            "attributes": attrs(e.attributes.iter()),
        })).collect::<Vec<_>>(),
    })
}

impl SpanExporter for JsonlExporter {
    async fn export(&self, batch: Vec<SpanData>) -> OTelSdkResult {
        let mut buf = Vec::new();
        for s in &batch {
            let _ = serde_json::to_writer(&mut buf, &span_json(s));
            buf.push(b'\n');
        }
        let mut f = self
            .file
            .lock()
            .map_err(|_| OTelSdkError::InternalFailure("trace file lock poisoned".into()))?;
        f.write_all(&buf)
            .map_err(|e| OTelSdkError::InternalFailure(e.to_string()))
    }
}
