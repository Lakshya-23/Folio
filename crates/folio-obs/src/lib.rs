//! Tracing setup, OTel export to LangSmith, JSONL fallback, span name conventions.
//!
//! Spans flow `tracing` → `tracing-opentelemetry` → OTel SDK → exporters:
//! - always: JSONL file (`FOLIO_TRACE_FILE`), read by the viewer's `/traces` page;
//! - when `LANGSMITH_API_KEY` is set: OTLP/HTTP protobuf to LangSmith.
//!
//! Prompt/response content is never recorded by Folio's own spans. genai's content capture stays
//! off unless `OTEL_INSTRUMENTATION_GENAI_CAPTURE_MESSAGE_CONTENT=true` is set. Keys are never recorded.

pub mod jsonl;
pub mod semconv;

use std::collections::HashMap;

use folio_core::Config;
use opentelemetry::KeyValue;
use opentelemetry::trace::TracerProvider as _;
use opentelemetry_otlp::{WithExportConfig, WithHttpConfig};
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::trace::SdkTracerProvider;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer};

/// Where spans are going, for `folio doctor` and startup logs.
#[derive(Debug, Clone)]
pub struct ObsStatus {
    pub trace_file: Option<String>,
    pub langsmith: Option<String>,
    pub warning: Option<String>,
}

/// Flushes and shuts down exporters on drop.
pub struct ObsGuard {
    provider: Option<SdkTracerProvider>,
    pub status: ObsStatus,
}

impl Drop for ObsGuard {
    fn drop(&mut self) {
        if let Some(p) = self.provider.take() {
            let _ = p.force_flush();
            let _ = p.shutdown();
        }
    }
}

// genai emits its own chat spans too; Folio's `chat` span already carries the gen_ai.* attributes, so
// exporting both would count every model call twice in LangSmith.
const SPAN_TARGETS: &str = "warn,folio_cli=info,folio_llm=info,folio_graph=info,folio_derive=info,\
folio_context=info,folio_agents=info,folio_api=info,folio_mcp=info";

fn langsmith_key() -> Option<String> {
    folio_core::keys::get("LANGSMITH_API_KEY")
}

/// Install the global subscriber. `stderr_filter` controls console logs (default `RUST_LOG` or `warn`).
/// Never fails: exporter problems degrade to console-only with a warning.
pub fn init(cfg: &Config, service: &str) -> ObsGuard {
    let console = tracing_subscriber::fmt::layer()
        .with_writer(std::io::stderr)
        .with_target(false)
        .compact()
        .with_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn")));

    let mut status = ObsStatus {
        trace_file: None,
        langsmith: None,
        warning: None,
    };

    let resource = Resource::builder()
        .with_attributes([
            KeyValue::new("service.name", service.to_string()),
            KeyValue::new("service.version", env!("CARGO_PKG_VERSION")),
        ])
        .build();
    let mut builder = SdkTracerProvider::builder().with_resource(resource);

    match jsonl::JsonlExporter::open(&cfg.obs.trace_file) {
        Ok(exp) => {
            builder = builder.with_batch_exporter(exp);
            status.trace_file = Some(cfg.obs.trace_file.display().to_string());
        }
        Err(e) => status.warning = Some(format!("trace file disabled: {e}")),
    }

    if let Some(key) = langsmith_key() {
        let headers = HashMap::from([
            ("x-api-key".to_string(), key),
            (
                "Langsmith-Project".to_string(),
                cfg.obs.langsmith_project.clone(),
            ),
        ]);
        match opentelemetry_otlp::SpanExporter::builder()
            .with_http()
            .with_endpoint(cfg.obs.langsmith_endpoint.clone())
            .with_headers(headers)
            .build()
        {
            Ok(exp) => {
                builder = builder.with_batch_exporter(exp);
                status.langsmith = Some(format!(
                    "{} (project {})",
                    cfg.obs.langsmith_endpoint, cfg.obs.langsmith_project
                ));
            }
            Err(e) => status.warning = Some(format!("LangSmith exporter disabled: {e}")),
        }
    }

    let provider = builder.build();
    let tracer = provider.tracer("folio");
    let otel = tracing_opentelemetry::layer()
        .with_tracer(tracer)
        .with_filter(EnvFilter::new(SPAN_TARGETS));

    let _ = tracing_subscriber::registry()
        .with(console)
        .with(otel)
        .try_init();

    if let Some(w) = &status.warning {
        tracing::warn!("{w}");
    }
    ObsGuard {
        provider: Some(provider),
        status,
    }
}
