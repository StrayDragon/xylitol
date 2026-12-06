## 现状

`factory.rs` 里 `thread_local!` 暂存六个旋钮，`build_provider_with_hooks` 在建模型时 `.take()` 消费，
取不到时回落 `std::env::var`。消费语义是「下一次构造 provider 时生效」。

问题有三层：

1. **时序耦合**：测试必须先摆状态、再触发构造，顺序错了就静默退回默认文本。
2. **线程亲和**：`thread_local` 在 `#[tokio::test(flavor = "multi_thread")]` 下随任务迁移失效。
3. **双通道**：env 与 thread-local 在同一函数里混合，谁生效取决于谁非空，难以推理。

## 方案

把脚本变成装配输入，而不是进程全局：

- `FakeScript` 是纯数据；`FakeScriptHandle` 是共享句柄，谁装配 agent 谁持有。
- 构造点只认 handle，不再读 env。env 只在 `boot()` 这个进程边界解析一次。
- `.take()` 语义保留（每次构造消费一次），因此「多轮各取一次」的既有测试行为不变。
- 装配侧统一经 `BuildAgentOptions.fake_script` 下发，与 `env` / `cwd` 同一层。

## 取舍

**为什么不把脚本放进 `XyModelConfig`**：那是跨仓契约（`x-magpie` 连接器消费模型条目），
塞测试专用旋钮会污染产品 schema。

**为什么保留 `.take()`**：改成「读而不消费」会让同一场景的多轮都拿到同一段文本，
与既有 BDD 场景的预期不符；消费语义是既有行为契约。

**为什么 `build_provider` 保留**：`XyModelBuilder` 的签名是单参数闭包，
空脚本默认值让不关心 fake 输出的调用点无需改动。
