//! 时间上下文传感器：注入可手动时钟与纯 Rust 民用历格式化，按静默阈值控制注入频率。

use crate::assembly::HostError;
use crate::sensors::envelope::{
    ContextDeltaEnvelope, ContextSensor, DeltaAction, SensorContext, last_context_delta,
    previous_context_delta,
};
use async_trait::async_trait;

/// 时间上下文静默阈值与时区偏移配置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimeContextConfig {
    pub min_elapsed_ms: i64,
    pub tz_offset_secs: i32,
}

impl Default for TimeContextConfig {
    fn default() -> Self {
        Self {
            min_elapsed_ms: 900_000,
            tz_offset_secs: 0,
        }
    }
}

/// 基于注入时钟的时间上下文传感器。
#[derive(Debug, Clone, Default)]
pub struct TimeContextSensor {
    config: TimeContextConfig,
}

impl TimeContextSensor {
    /// 构造默认阈值的时间传感器。
    pub fn new() -> Self {
        Self::default()
    }

    /// 以显式配置构造时间传感器。
    pub fn with_config(config: TimeContextConfig) -> Self {
        Self { config }
    }
}

#[async_trait]
impl ContextSensor for TimeContextSensor {
    fn id(&self) -> &str {
        "time_context"
    }

    async fn sample(
        &self,
        ctx: &SensorContext<'_>,
    ) -> Result<Vec<ContextDeltaEnvelope>, HostError> {
        let now_ms = ctx.clock.now_ms();
        let previous = previous_context_delta(ctx.epoch_facts, ctx.active_epoch, "time:clock");
        let (action, elapsed_ms) = match previous {
            None => (DeltaAction::Update, None),
            Some(data) => {
                let fact_created_at_ms =
                    last_context_delta(ctx.epoch_facts, "time:clock").map(|(_, created)| created);
                let previous_ms = data
                    .get("meta")
                    .and_then(|meta| meta.get("injected_at_ms"))
                    .and_then(|v| v.as_i64())
                    .or_else(|| data.get("injected_at_ms").and_then(|v| v.as_i64()))
                    .or(fact_created_at_ms);
                match previous_ms {
                    Some(previous_ms) => {
                        let elapsed_ms = now_ms.saturating_sub(previous_ms);
                        let same_day = civil_date(previous_ms, self.config.tz_offset_secs)
                            == civil_date(now_ms, self.config.tz_offset_secs);
                        if same_day && elapsed_ms < self.config.min_elapsed_ms {
                            return Ok(Vec::new());
                        }
                        (DeltaAction::Supersede, Some(elapsed_ms))
                    }
                    None => (DeltaAction::Update, None),
                }
            }
        };

        let formatted = format_datetime(now_ms, self.config.tz_offset_secs);
        let rendered_text = match elapsed_ms {
            Some(elapsed) => format!(
                "Current time: {formatted} (elapsed {} since last context update)",
                format_elapsed(elapsed)
            ),
            None => format!("Current time: {formatted}"),
        };
        let content_hash = blake3::hash(rendered_text.as_bytes()).to_hex().to_string();
        Ok(vec![ContextDeltaEnvelope {
            key: "time:clock".into(),
            action,
            content_hash,
            rendered_text,
            meta: Some(serde_json::json!({
                "injected_at_ms": now_ms,
                "tz_offset_secs": self.config.tz_offset_secs,
            })),
        }])
    }
}

fn civil_date(ms: i64, tz_offset_secs: i32) -> (i64, u32, u32) {
    let local_ms = ms.saturating_add(i64::from(tz_offset_secs) * 1000);
    let days = local_ms.div_euclid(86_400_000);
    civil_from_days(days)
}

/// Howard Hinnant civil-from-days：将自 1970-01-01 起的天数转换为公历年月日。
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (
        if month <= 2 { year + 1 } else { year },
        month as u32,
        day as u32,
    )
}

fn format_datetime(ms: i64, tz_offset_secs: i32) -> String {
    let local_ms = ms.saturating_add(i64::from(tz_offset_secs) * 1000);
    let days = local_ms.div_euclid(86_400_000);
    let day_ms = local_ms.rem_euclid(86_400_000);
    let (year, month, day) = civil_from_days(days);
    let total_secs = day_ms / 1000;
    let hour = total_secs / 3600;
    let minute = (total_secs % 3600) / 60;
    let second = total_secs % 60;
    let sign = if tz_offset_secs < 0 { '-' } else { '+' };
    let offset = i64::from(tz_offset_secs).abs();
    let offset_hours = offset / 3600;
    let offset_minutes = (offset % 3600) / 60;
    format!(
        "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}{sign}{offset_hours:02}:{offset_minutes:02}"
    )
}

fn format_elapsed(elapsed_ms: i64) -> String {
    let elapsed_ms = elapsed_ms.max(0);
    if elapsed_ms >= 3_600_000 {
        format!(
            "{}h {}m",
            elapsed_ms / 3_600_000,
            (elapsed_ms % 3_600_000) / 60_000
        )
    } else if elapsed_ms >= 60_000 {
        format!("{}m", elapsed_ms / 60_000)
    } else {
        format!("{}s", elapsed_ms / 1000)
    }
}
