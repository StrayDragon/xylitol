//! - else debug builds (`cfg(debug_assertions)`) → same default
pub mod config;
mod fanout;
mod file_reporter;
pub mod otel;
pub mod plugin;
pub mod timing;

use std::io::Write;
use std::path::Path;
use std::sync::Mutex;

pub use fanout::FanoutReporter;
pub use file_reporter::FileTraceReporter;
pub use timing::{print_timings, reset_timings, time};

use config::{OtelConfig, OtelObservationIo};
use xylitol_plugin_sdk::{ObsGate, ObsGateState, ObservationIoTier};

const DEFAULT_FILTER: &str = "xylitol=debug,warn";

pub fn init_logging(agent_dir: &Path, otel: &OtelConfig) -> Option<ObsGateState> {
    let want_log = logging_requested();
    let want_provider = provider_trace_requested(want_log);
    let otel_reporter = otel::install::try_build_otlp_reporter(otel);

    if !want_log && !want_provider && otel_reporter.is_none() {
        if xylitol_plugin_sdk::obs_gate::span_collect_active() {
            return None;
        }
        return Some(ObsGateState::OFF);
    }

    let log_dir = agent_dir.join("logs");
    std::fs::create_dir_all(&log_dir).ok()?;

    if want_log {
        let log_path = log_dir.join("xylitol.log");
        let file = open_append(&log_dir, &log_path)?;
        let filter = level_filter();
        match env_logger::Builder::new()
            .filter_level(log::LevelFilter::Warn)
            .parse_filters(&filter)
            .target(env_logger::Target::Pipe(Box::new(MutexWriter(Mutex::new(
                file,
            )))))
            .format(|buf, record| {
                writeln!(
                    buf,
                    "{} {:5} {} - {}",
                    buf.timestamp_millis(),
                    record.level(),
                    record.target(),
                    record.args()
                )
            })
            .try_init()
        {
            Ok(()) => {
                log::info!(
                    target: "xylitol::logging",
                    "logging enabled path={}",
                    log_path.display()
                );
            }
            Err(e) => {
                if let Some(mut f) = open_append(&log_dir, &log_path) {
                    let _ = writeln!(
                        f,
                        "xylitol::logging WARN env_logger init failed ({e}); \
                         level log sink inactive; provider-trace / otel may still run \
                         under the same logs/ dir"
                    );
                    let _ = f.flush();
                }
            }
        }
    }

    let mut fanout = FanoutReporter::new(Vec::new());
    let mut emit_spans = false;

    if want_provider {
        let trace_path = log_dir.join("provider-trace.jsonl");
        match FileTraceReporter::open(trace_path.clone()) {
            Ok(reporter) => {
                fanout.push(reporter);
                emit_spans = true;
                log::info!(
                    target: "xylitol::logging",
                    "provider trace enabled path={}",
                    trace_path.display()
                );
            }
            Err(e) => {
                log::warn!(target: "xylitol::logging", "provider trace open failed: {e}");
            }
        }
    }

    if let Some(otel_r) = otel_reporter {
        fanout.push_box(otel_r);
        emit_spans = true;
        log::info!(
            target: "xylitol::otel",
            "OTLP export enabled exporter=otlp-http"
        );
    }

    if xylitol_plugin_sdk::obs_gate::span_collect_active() {
        return None;
    }
    if !fanout.is_empty() {
        fastrace::set_reporter(fanout, fastrace::collector::Config::default());
    }
    Some(ObsGateState {
        active: emit_spans,
        observation_io: tier_of(&otel.observation_io),
        tool_observation_io: tier_of(&otel.tool_observation_io),
    })
}

pub fn init_logging_into(
    agent_dir: &Path,
    otel: &OtelConfig,
    gate: &ObsGate,
) -> Option<ObsGateState> {
    let state = init_logging(agent_dir, otel)?;
    gate.apply(state);
    Some(state)
}

fn tier_of(io: &OtelObservationIo) -> ObservationIoTier {
    match io {
        OtelObservationIo::None => ObservationIoTier::None,
        OtelObservationIo::Truncated => ObservationIoTier::Truncated,
        OtelObservationIo::Full => ObservationIoTier::Full,
    }
}

pub fn flush_observability() {
    fastrace::flush();
}

fn logging_requested() -> bool {
    if std::env::var_os("RUST_LOG").is_some_and(|v| !v.is_empty()) {
        return true;
    }
    if std::env::var_os("XYLITOL_DEBUG").is_some_and(is_truthy) {
        return true;
    }
    if std::env::var_os("XYLITOL_NO_LOGGING").is_some_and(is_truthy) {
        return false;
    }
    cfg!(debug_assertions)
}

fn provider_trace_requested(logging_on: bool) -> bool {
    if std::env::var_os("XYLITOL_PROVIDER_TRACE").is_some_and(is_truthy) {
        return true;
    }
    if std::env::var_os("XYLITOL_PROVIDER_TRACE").is_some_and(is_falsey) {
        return false;
    }
    logging_on
}

fn level_filter() -> String {
    if let Ok(v) = std::env::var("RUST_LOG")
        && !v.is_empty()
    {
        return v;
    }
    DEFAULT_FILTER.to_string()
}

fn open_append(dir: &Path, path: &Path) -> Option<std::fs::File> {
    std::fs::create_dir_all(dir).ok()?;
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(path).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    let _ = file.flush();
    Some(file)
}

fn is_truthy(v: std::ffi::OsString) -> bool {
    let s = v.to_string_lossy();
    matches!(
        s.as_ref(),
        "1" | "true" | "yes" | "on" | "TRUE" | "YES" | "ON"
    )
}

fn is_falsey(v: std::ffi::OsString) -> bool {
    let s = v.to_string_lossy();
    matches!(
        s.as_ref(),
        "0" | "false" | "no" | "off" | "FALSE" | "NO" | "OFF"
    )
}

struct MutexWriter(Mutex<std::fs::File>);

impl Write for MutexWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_append_creates_file_and_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("logs");
        let path = dir.join("xylitol.log");
        let _ = open_append(&dir, &path).expect("open_append succeeds");
        assert!(path.exists());
        let mut f = open_append(&dir, &path).unwrap();
        assert!(writeln!(f, "line1").is_ok());
        let mut f2 = open_append(&dir, &path).unwrap();
        assert!(writeln!(f2, "line2").is_ok());
        let contents = std::fs::read_to_string(&path).unwrap();
        assert!(contents.contains("line1") && contents.contains("line2"));
    }

    #[test]
    fn is_truthy_matches_common_values() {
        assert!(is_truthy("1".into()));
        assert!(is_truthy("true".into()));
        assert!(!is_truthy("0".into()));
        assert!(is_falsey("0".into()));
    }

    #[test]
    fn init_logging_into_applies_the_computed_state() {
        let tmp = tempfile::tempdir().unwrap();
        let gate = ObsGate::new();
        let state = init_logging_into(tmp.path(), &crate::config::OtelConfig::default(), &gate)
            .expect("gate state computed");
        assert_eq!(gate.snapshot(), state);
    }
}
