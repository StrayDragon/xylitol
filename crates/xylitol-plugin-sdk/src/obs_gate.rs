use std::sync::Arc;
use std::sync::LazyLock;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};

use fastrace::collector::{Config, Reporter, SpanRecord};

pub const PROVIDER_TRACE_TEXT_MAX: usize = 4096;

pub const OBSERVATION_IO_FULL_MAX: usize = 65_536;

pub fn truncate_observation_text(text: &str, max: usize) -> (String, bool) {
    let count = text.chars().count();
    if count <= max {
        return (text.to_string(), false);
    }
    (text.chars().take(max).collect(), true)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum ObservationIoTier {
    #[default]
    None = 0,
    Truncated = 1,
    Full = 2,
}

impl ObservationIoTier {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Truncated,
            2 => Self::Full,
            _ => Self::None,
        }
    }

    pub fn max_chars(self) -> Option<usize> {
        match self {
            Self::None => None,
            Self::Truncated => Some(PROVIDER_TRACE_TEXT_MAX),
            Self::Full => Some(OBSERVATION_IO_FULL_MAX),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ObsGateState {
    pub active: bool,
    pub observation_io: ObservationIoTier,
    pub tool_observation_io: ObservationIoTier,
}

impl ObsGateState {
    pub const OFF: Self = Self {
        active: false,
        observation_io: ObservationIoTier::None,
        tool_observation_io: ObservationIoTier::None,
    };

    pub fn active_none_io() -> Self {
        Self {
            active: true,
            observation_io: ObservationIoTier::None,
            tool_observation_io: ObservationIoTier::None,
        }
    }
}

#[derive(Debug, Default)]
struct GateAtomics {
    active: AtomicBool,
    observation_io: AtomicU8,
    tool_observation_io: AtomicU8,
}

#[derive(Clone, Debug)]
pub struct ObsGate(Arc<GateAtomics>);

impl Default for ObsGate {
    fn default() -> Self {
        Self::process()
    }
}

impl ObsGate {
    pub fn new() -> Self {
        Self(Arc::new(GateAtomics::default()))
    }

    pub fn process() -> Self {
        PROCESS_GATE.clone()
    }

    pub fn snapshot(&self) -> ObsGateState {
        ObsGateState {
            active: self.provider_trace_active(),
            observation_io: self.observation_io_tier(),
            tool_observation_io: self.tool_observation_io_tier(),
        }
    }

    pub fn apply(&self, state: ObsGateState) {
        self.set_provider_trace_active(state.active);
        self.set_observation_io_tier(state.observation_io);
        self.set_tool_observation_io_tier(state.tool_observation_io);
    }

    pub fn set_provider_trace_active(&self, active: bool) {
        self.0.active.store(active, Ordering::Relaxed);
    }

    #[inline]
    pub fn provider_trace_active(&self) -> bool {
        self.0.active.load(Ordering::Relaxed)
    }

    pub fn set_observation_io_tier(&self, tier: ObservationIoTier) {
        self.0.observation_io.store(tier as u8, Ordering::Relaxed);
    }

    #[inline]
    pub fn observation_io_tier(&self) -> ObservationIoTier {
        ObservationIoTier::from_u8(self.0.observation_io.load(Ordering::Relaxed))
    }

    pub fn set_tool_observation_io_tier(&self, tier: ObservationIoTier) {
        self.0
            .tool_observation_io
            .store(tier as u8, Ordering::Relaxed);
    }

    #[inline]
    pub fn tool_observation_io_tier(&self) -> ObservationIoTier {
        ObservationIoTier::from_u8(self.0.tool_observation_io.load(Ordering::Relaxed))
    }
}

static PROCESS_GATE: LazyLock<ObsGate> = LazyLock::new(ObsGate::new);

pub fn set_provider_trace_active(active: bool) {
    ObsGate::process().set_provider_trace_active(active);
}

#[inline]
pub fn provider_trace_active() -> bool {
    ObsGate::process().provider_trace_active()
}

pub fn set_observation_io_tier(tier: ObservationIoTier) {
    ObsGate::process().set_observation_io_tier(tier);
}

#[inline]
pub fn observation_io_tier() -> ObservationIoTier {
    ObsGate::process().observation_io_tier()
}

pub fn set_tool_observation_io_tier(tier: ObservationIoTier) {
    ObsGate::process().set_tool_observation_io_tier(tier);
}

#[inline]
pub fn tool_observation_io_tier() -> ObservationIoTier {
    ObsGate::process().tool_observation_io_tier()
}

static SPAN_SINK: Mutex<Option<std::sync::Arc<Mutex<Vec<SpanRecord>>>>> = Mutex::new(None);
static SPAN_COLLECT_EXCL: Mutex<()> = Mutex::new(());
static SPAN_COLLECT_ACTIVE: AtomicUsize = AtomicUsize::new(0);

struct DemuxReporter;

fn append_spans(spans: Vec<SpanRecord>) {
    if let Some(buf) = SPAN_SINK.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        buf.lock().unwrap_or_else(|e| e.into_inner()).extend(spans);
    }
}

impl Reporter for DemuxReporter {
    fn report(&mut self, spans: Vec<SpanRecord>) {
        append_spans(spans);
    }
}

fn ensure_demux_reporter() {
    fastrace::set_reporter(DemuxReporter, Config::default());
}

pub fn span_collect_active() -> bool {
    SPAN_COLLECT_ACTIVE.load(Ordering::SeqCst) > 0
}

pub struct SpanCollectScope {
    buf: std::sync::Arc<Mutex<Vec<SpanRecord>>>,
    prev: Option<std::sync::Arc<Mutex<Vec<SpanRecord>>>>,
    _excl: MutexGuard<'static, ()>,
}

impl SpanCollectScope {
    pub fn enter() -> Self {
        let excl = SPAN_COLLECT_EXCL.lock().unwrap_or_else(|e| e.into_inner());
        ensure_demux_reporter();
        let buf = std::sync::Arc::new(Mutex::new(Vec::new()));
        let prev = SPAN_SINK
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .replace(std::sync::Arc::clone(&buf));
        SPAN_COLLECT_ACTIVE.fetch_add(1, Ordering::SeqCst);
        Self {
            buf,
            prev,
            _excl: excl,
        }
    }

    pub fn records(&self) -> Vec<SpanRecord> {
        self.buf.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn records_for(&self, session_id: &str) -> Vec<SpanRecord> {
        self.records()
            .into_iter()
            .filter(|s| {
                s.properties
                    .iter()
                    .any(|(k, v)| k == "xylitol.session.id" && v == session_id)
            })
            .collect()
    }
}

impl Drop for SpanCollectScope {
    fn drop(&mut self) {
        *SPAN_SINK.lock().unwrap_or_else(|e| e.into_inner()) = self.prev.take();
        SPAN_COLLECT_ACTIVE.fetch_sub(1, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn independent_gates_do_not_share_state() {
        let a = ObsGate::new();
        let b = ObsGate::new();
        a.set_provider_trace_active(true);
        a.set_observation_io_tier(ObservationIoTier::Full);
        a.set_tool_observation_io_tier(ObservationIoTier::Truncated);
        assert!(a.provider_trace_active());
        assert!(!b.provider_trace_active());
        assert_eq!(b.observation_io_tier(), ObservationIoTier::None);
        assert_eq!(b.tool_observation_io_tier(), ObservationIoTier::None);
    }

    #[test]
    fn clones_share_one_gate() {
        let gate = ObsGate::new();
        let same = gate.clone();
        gate.set_provider_trace_active(true);
        assert!(same.provider_trace_active());
    }

    #[test]
    fn snapshot_apply_roundtrip() {
        let gate = ObsGate::new();
        let state = ObsGateState {
            active: true,
            observation_io: ObservationIoTier::Truncated,
            tool_observation_io: ObservationIoTier::Full,
        };
        gate.apply(state);
        assert_eq!(gate.snapshot(), state);
        gate.apply(ObsGateState::OFF);
        assert_eq!(gate.snapshot(), ObsGateState::OFF);
    }
}
