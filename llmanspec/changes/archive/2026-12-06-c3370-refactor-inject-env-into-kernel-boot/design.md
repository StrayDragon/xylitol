# 设计

## 注入点

配置解析这条链已经具备注入能力：`load_app_config_detailed_with(cli_config, get_env, cwd, sections)`，
`resolve_assembly_with` / `bootstrap_with` 也接受 `get_env`。缺的是把「用哪个 get_env」提升为启动输入。

## 类型

```rust
pub type EnvLookup = std::sync::Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;
```

用 `Arc` 而不是泛型，是因为它要穿过 `BootOptions`（会被 clone、被 `SubagentTool` 持有）与异步边界；
`Send + Sync` 保证可以跨线程使用。

## 传播规则

统一规则：**有注入值用注入值，没有则回落到 `process_get_env`**。
生产调用方不传 `env`，行为与今天完全一致；测试传一个 `HashMap` 支撑的闭包。

涉及的落点：

| 位置 | 今天 | 改后 |
|---|---|---|
| `bootstrap.rs` `bootstrap` / `resolve_assembly` | 硬编码 `process_get_env` | `input.env` 或回落 |
| `boot.rs` agent 目录 | `dirs::home_dir()` | 同一 env |
| `external_plugin.rs` `plugin_bin_dir` | 直接读 env | `plugin_bin_dir_with(get_env)` |
| `composition.rs` `build_baseline` | `LogSessionStore::default_dir()` | 用 `options.env` |

## 为什么不让测试继续 `set_var`

互斥只是让竞争不发生，没有消除「测试写进程全局状态」这件事本身。
显式注入后读者与写者都不再触碰进程 env，测试可以并行且结果确定。

## 风险与边界

- 公共结构体新增字段会波及构造点：`BootOptions` / `BuildAgentOptions` 的 `Default` 与各调用点需同步。
- 若某个 env 读取点没有走注入，测试仍会漏读进程 env；验收用「裸二进制高并发零失败」兜底。
- `XYLITOL_FAKE_*` 属于 fake provider 的运行期旋钮，测试并不设置它们，本次不改。

## 实现中补出的三处缝

侦察阶段只看到 `bootstrap.rs` 的 `process_get_env`，实施时又发现三处仍在读进程 env：

1. **`ConfigPlugin::apply`** 自己调用 `load_app_config_detailed` 与 `dirs::home_dir()`，
   所以 `boot_ctx` 路径（不经过 `bootstrap`）仍读环境变量。
2. **reload 的 `load_config`** 用 `load_app_config`，即 ambient env；重载会读到与启动不同的配置。
3. **`cwd` 同样是隐式全局**：`resolve_project_dir_with` 从 cwd 逐级向上找 `.xylitol`，
   测试的 cwd 是仓库目录时会命中真实 `~/.xylitol`，把用户配置当项目配置加载。

因此本次把 `cwd` 也做成启动输入，并让测试用 `XYLITOL_PROJECT_DIR` 指向空目录来切断项目层。
