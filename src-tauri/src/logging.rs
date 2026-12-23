//! Console plus a rotating log file in the data folder. Transcripts and keys are never logged.

use std::path::Path;
use std::sync::OnceLock;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{fmt, reload, EnvFilter, Registry};

const KEPT_DAYS: usize = 5;

static FILTER: OnceLock<reload::Handle<EnvFilter, Registry>> = OnceLock::new();

/// `RUST_LOG`, when set, wins over the setting.
fn filter(debug: bool) -> EnvFilter {
    let mut filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        EnvFilter::new(if debug {
            "info,carbonstt_lib=debug"
        } else {
            "info"
        })
    });
    // Below `info` these write out messages and typed text, which includes dictations.
    for quiet in ["tungstenite=info", "tokio_tungstenite=info", "enigo=info"] {
        if let Ok(directive) = quiet.parse() {
            filter = filter.add_directive(directive);
        }
    }
    filter
}

pub fn init(data_dir: &Path, debug: bool) {
    let (layer, handle) = reload::Layer::new(filter(debug));
    let file = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("carbonstt")
        .filename_suffix("log")
        .max_log_files(KEPT_DAYS)
        .build(data_dir)
        .ok()
        .map(|appender| fmt::layer().with_ansi(false).with_writer(appender));
    let _ = tracing_subscriber::registry()
        .with(layer)
        .with(fmt::layer())
        .with(file)
        .try_init();
    let _ = FILTER.set(handle);
}

pub fn set_debug(debug: bool) {
    if let Some(handle) = FILTER.get() {
        let _ = handle.reload(filter(debug));
    }
}
