//! 纯内存事件总线与两阶段无缝重连引擎（Cursor Catch-up）。

use crate::upcaster::UpcasterRegistry;
use std::sync::Arc;
use tokio::sync::{broadcast, mpsc};
use tokio_util::sync::CancellationToken;
use xylitol_sdk::{CoreError, EphemeralDelta, FactEnvelope, FactStore, ThreadId};

/// 纯内存广播总线：分别承载「已提交 `[[Fact]]`」与「可丢弃 `[[EphemeralDelta]]`」。
#[derive(Clone)]
pub struct EventBus {
    fact_tx: broadcast::Sender<FactEnvelope>,
    delta_tx: broadcast::Sender<EphemeralDelta>,
}

impl EventBus {
    /// 创建带指定环形缓冲容量的内存广播总线。
    pub fn new(fact_capacity: usize, delta_capacity: usize) -> Self {
        let (fact_tx, _) = broadcast::channel(fact_capacity.max(16));
        let (delta_tx, _) = broadcast::channel(delta_capacity.max(32));
        Self { fact_tx, delta_tx }
    }

    /// 广播已通过 `tx.commit()` 落盘的 `[[Fact]]`。
    pub fn publish_fact(&self, envelope: FactEnvelope) {
        let _ = self.fact_tx.send(envelope);
    }

    /// 广播瞬态增量（背压可丢弃，绝不写库）。
    pub fn publish_delta(&self, delta: EphemeralDelta) {
        let _ = self.delta_tx.send(delta);
    }

    /// 订阅已提交 `[[Fact]]` 实时流。
    pub fn subscribe_facts(&self) -> broadcast::Receiver<FactEnvelope> {
        self.fact_tx.subscribe()
    }

    /// 订阅 `[[EphemeralDelta]]` 瞬态流。
    pub fn subscribe_deltas(&self) -> broadcast::Receiver<EphemeralDelta> {
        self.delta_tx.subscribe()
    }
}

/// 两阶段无缝重连追赶引擎：
/// 1. 先订阅内存实时总线；
/// 2. 再按 `from_global_seq` 分页拉取存储积压并推进 `watermark`；
/// 3. 按 `global_seq` 去重切入实时流；遇 `Lagged` 或序号空洞自动回库补齐，保证零丢帧、零重复。
pub async fn subscribe_with_catchup(
    store: Arc<dyn FactStore>,
    upcasters: Arc<UpcasterRegistry>,
    bus: EventBus,
    from_global_seq: u64,
    thread_filter: Option<ThreadId>,
    out_tx: mpsc::Sender<FactEnvelope>,
    cancel: CancellationToken,
) -> Result<(), CoreError> {
    // ~keep 铁律（@req:r6）：必须在任何存储查询之前先订阅 live_rx，封死积压与实时流交接漏帧窗口。
    let mut live_rx = bus.subscribe_facts();
    let mut watermark = from_global_seq;

    catch_up_backlog(
        &store,
        &upcasters,
        &mut watermark,
        &thread_filter,
        &out_tx,
        &cancel,
    )
    .await?;

    loop {
        let recv = tokio::select! {
            _ = cancel.cancelled() => return Ok(()),
            res = live_rx.recv() => res,
        };
        match recv {
            Ok(env) => {
                if env.global_seq <= watermark {
                    continue;
                }
                if env.global_seq > watermark + 1 {
                    catch_up_backlog(
                        &store,
                        &upcasters,
                        &mut watermark,
                        &thread_filter,
                        &out_tx,
                        &cancel,
                    )
                    .await?;
                    if env.global_seq <= watermark {
                        continue;
                    }
                }
                watermark = env.global_seq;
                if matches_filter(&env, &thread_filter) && out_tx.send(env).await.is_err() {
                    return Err(CoreError::SubscriberClosed);
                }
            }
            Err(broadcast::error::RecvError::Lagged(_)) => {
                catch_up_backlog(
                    &store,
                    &upcasters,
                    &mut watermark,
                    &thread_filter,
                    &out_tx,
                    &cancel,
                )
                .await?;
            }
            Err(broadcast::error::RecvError::Closed) => return Ok(()),
        }
    }
}

async fn catch_up_backlog(
    store: &Arc<dyn FactStore>,
    upcasters: &Arc<UpcasterRegistry>,
    watermark: &mut u64,
    thread_filter: &Option<ThreadId>,
    out_tx: &mpsc::Sender<FactEnvelope>,
    cancel: &CancellationToken,
) -> Result<(), CoreError> {
    const PAGE_SIZE: usize = 256;
    loop {
        if cancel.is_cancelled() {
            return Ok(());
        }
        let batch = store.read_from_global_seq(*watermark, PAGE_SIZE).await?;
        if batch.is_empty() {
            break;
        }
        for raw in batch {
            if cancel.is_cancelled() {
                return Ok(());
            }
            let env = upcasters.decode(raw)?;
            *watermark = env.global_seq;
            if matches_filter(&env, thread_filter) && out_tx.send(env).await.is_err() {
                return Err(CoreError::SubscriberClosed);
            }
        }
    }
    Ok(())
}

fn matches_filter(env: &FactEnvelope, filter: &Option<ThreadId>) -> bool {
    filter
        .as_ref()
        .is_none_or(|target| target == &env.thread_id)
}
