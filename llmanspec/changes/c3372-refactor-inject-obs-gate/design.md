# 设计：观测闸显式注入

## 现状

三个进程级原子量 + 一个 `thread_local` 作用域覆盖 + 一组自由函数读写。
生产侧唯一写入点是 obs 插件 `init_logging`；测试侧有多处裸写与读-改-写。

## 目标形状

```
ObsGate(Arc<GateAtomics>)
├─ ObsGate::new()       独立实例（测试 / 夹具）
├─ ObsGate::process()   进程实例 PROCESS_GATE
├─ snapshot() / apply() 整体读写
└─ 逐项 getter / setter
```

自由函数 `provider_trace_active()` 等保留，委托 `ObsGate::process()`，供没有句柄的插件走环境态。

## 注入路径

| 消费者 | 句柄来源 |
|---|---|
| runtime turn / iteration / tool span | `AgentCapabilities.obs_gate` |
| loop middleware span | `AgentCapabilities.obs_gate` |
| provider `ProviderRequestTrace` | `XyGenerateOptions.obs_gate` |
| token 估算 span | `EstimateOpts.obs_gate` |
| 压缩 span | `XyCompaction` 方法参数 `&ObsGate` |

`AgentCapabilities` 默认 `ObsGate::process()`，装配层未注入时行为与今天完全一致。

## 取舍

1. **为什么不把闸门塞进 `ObsSessionContext`**：那是会话归因数据（`PartialEq + Eq` 的纯值），闸门是句柄；
   混入会让归因类型不可比较，也让 provider 侧无法区分「归因」与「开关」。分开保持语义清晰。
2. **为什么删除 `ObsGateScope` 而不是修好它**：`thread_local` 在多线程 runtime 下必然失效；换成 `task_local`
   又无法跨越 `tokio::spawn`。句柄注入是唯一与执行模型无关的方案。
3. **为什么 `init_logging` 改为返回值**：写全局是竞态来源；返回值把「算出配置」与「装到哪」分离，调用方各自决定。
4. **为什么保留自由函数**：插件作者只依赖 `xylitol-plugin-sdk`；没有句柄的插件仍可用环境态，避免一次性破坏公共 API。

## 风险

- 注入点漏一处，该处仍读进程闸门 → 测试仍可能受全局影响。以「裸跑 BDD + 全局断言」压测验收覆盖。