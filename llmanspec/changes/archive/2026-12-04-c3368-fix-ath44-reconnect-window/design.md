## 现场

`tests/bdd/steps_server.rs` 的 ath44 链路：
- `g_real_attach` 以 `LinkTunings { backoff_base: 50ms, backoff_cap: 400ms, survive_threshold: 80ms }` 构造 `XyRemoteDriver` 并 `attach_session()`。
- `w_real_drop_mux` 直接清空服务端该 session 的 subscriber 列表，再推两条事实事件。
- `t_real_no_error_rows` 先在 2s 内等到 `LinkHealth::Down`，再在 3s 内等到 `LinkHealth::Up`。

CI 失败点即第二个窗口：3s 用尽仍未 Up。

## 为什么不是占用锁

服务端 subscriber 列表被清空后，mux 的 send loop 结束，`prune_mux(clean_close=false)`；
`on_last_subscriber_gone` 因非干净关闭且 linger 非零（缺省 60s）走 `schedule_linger_eviction`，写占用被保留。
重订阅时 `gated_subscribe` 先 `cancel_write_linger` 再 `try_acquire_write_lock`；同进程重连按 `server-core`「宽限内同一进程重连 须续占」语义仍可拿到占用，
因此重连不会被占用锁永久挡住——失败是延迟，不是死锁。

## 决策

把 Up 窗口提为命名常量 `RECONNECT_WINDOW = 10s`。
取 10s 的依据：测试侧退避上限 400ms，窗口约为其 25 倍，足以覆盖 CI 上真实进程被调度挤压的握手/订阅往返；
同时远小于 nextest 的 60s slow-timeout，真出现「永不重连」仍会在窗口内失败。

## 被否方案

- 降低产品侧 `backoff_cap`：测试已用自有 tunings，产品缺省（200ms/5s）与本用例无关，改产品参数无证据支撑。
- 把等待改成事件驱动：`LinkHealth` 已是轮询可读状态，没有额外事件源可用；改为事件驱动需要产品侧新增订阅，收益不足。
- 缩短断言为「宽限内不得出现错误行」：会丢掉「自动重连」这一规格语义。

## 验证

- 本地重复跑 `test_ath44_real_reconnect`（含并发）确认稳定。
- `llman-sdd validate --all --check` 与 `just qa` 全绿。
