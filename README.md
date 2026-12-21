<div align="center">
  <img src="assets/logo.svg" alt="XYlitol" width="160" height="160"/>

  # XYlitol

  [![](https://img.shields.io/github/actions/workflow/status/straydragon/xylitol/ci.yaml?style=flat-square&logo=github&label=CI)](https://github.com/straydragon/xylitol/actions)
  [![](https://img.shields.io/badge/license-MIT-blue?style=flat-square)](LICENSE)

</div>

---

XYlitol 是一个实验性 Coding Agent。默认界面是终端界面（TUI），另提供一次性输出模式（Print）。支持 OpenAI 兼容接口与 Anthropic Messages 接口两类模型服务。内置工具执行和 MCP（Model Context Protocol）。

> [!WARNING]
> **警告：预发布阶段（0.0.0-pre）**
> 配置格式、命令行行为和数据格式可能随时变动，已知存在不稳定和缺陷。不要用于生产环境，也不要存放不可丢失的数据。

## 截图展示

<img src="https://github.com/user-attachments/assets/4364424f-3e5e-4a41-82b2-648e8f8031ca" alt="xylitol-demo-pre-1" width="400">

## 工作原理

```text
XYlitol TUI（客户端） ⇄ JSON-RPC 2.0（HTTP POST /rpc、WebSocket WS /rpc） ⇄ xylitol serve（宿主进程 host） ⇄ 模型服务商 / MCP / 项目文件
```

TUI 只负责键盘输入、界面渲染和终端（TTY）适配等端侧能力。模型、会话、工具执行、MCP 和项目信任（trust）由 host 承担。TUI 默认连接本机 host（`127.0.0.1:18790`）；若该口未在听，会自动拉起一个独立 Host（最后客户端断开后约 30 秒退出）。显式 `xylitol serve` 保持常驻。关闭 TUI 不会立刻杀掉自动拉起的 host。Print 和库嵌入在同一进程内直接调用运行时（runtime），不经过跨进程线协议（wire protocol）。

## 快速开始

### 1. 构建

从源码构建。`rust-toolchain.toml` 固定了 nightly 工具链，rustup 会自动安装。

codemode 插件的 JS guest（`guest.wasm`）在构建时由源码编译为 `wasm32-wasip1`，需要 WASI SDK 24。一条命令装到默认位置：

```bash
just wasi-sdk
```

```bash
git clone https://github.com/straydragon/xylitol && cd xylitol
cargo build --release --locked
```

构建脚本优先读 `WASI_SDK_PATH`，未设置时回退到 `~/.local/share/wasi-sdk-24`（即 `just wasi-sdk` 的安装位置），所以无需 export。只有装在别处时才需要 `export WASI_SDK_PATH=/path/to/wasi-sdk`。guest wasm 只在首次构建时编译，之后走缓存。

### 2. 配置模型

配置文件可以放在全局配置目录（默认 `~/.config/xylitol/config.yaml`）或项目的 `.xylitol/config.yaml`。项目配置覆盖全局配置。同层的 `conf.d/*.yaml` 片段在该层 `config.yaml` 之后按文件名升序合并，供插件写入生成内容（如 magpie 模型目录）；片段同样受未知键硬失败约束。

```bash
xylitol config init
cp configs/secret.env.example .xylitol/secret.env
```

`xylitol config init` 生成全局最小配置（`~/.config/xylitol/config.yaml`）；项目级配置放 `.xylitol/config.yaml`，覆盖全局配置。

然后在 `models.entries` 下添加至少一个模型条目，并设置 `models.default_model`。

API 密钥（API key）用 `{{ secret.DEEPSEEK_API_KEY }}` 这样的模板从 `secret.env` 引用。不要把密钥写进 YAML。`xylitol config schema` 输出完整配置 schema。

#### Provider preset 迁移

内置 provider preset 已回滚。旧配置里的 `models.<alias>.preset` 与顶层 `provider_presets` 会在加载期硬失败，不再静默忽略。迁移方式二选一：

- 展开为显式字段：`provider` / `model` / `base_url` / `api`（可选 `compat`）。
- 把多端差异交给网关，模型条目指向网关地址。

#### Agent 预设

`agents.profiles` 可声明 persona、system prompt 与工具目录；`agents.default_profile` 指定默认预设，也可用 `--agent-profile <name>` 按会话选择：

```yaml
agents:
  default_profile: "default"
  profiles:
    review:
      model: "deepseek-v4-flash"
      persona: "You are a strict code reviewer."
      system_prompt: "Focus on correctness and regressions."
      tools: [read, -bash, +ffgrep]
```

persona 会排在 profile `system_prompt` 之前（空行分隔）；profile `tools` 非空时覆盖全局 `tools` 列表。

#### LSP / DAP

配置 `lsp` / `dap` 后，模型可使用压缩后的语言服务与调试工具；缺省不装配、不启动子进程：

```yaml
lsp:
  backend: "basedpyright-langserver --stdio"
  language: "python"
  compression: true

dap:
  backend: "python3 -m debugpy.adapter"
  compression: true
```

- LSP 工具：`lsp_diagnostics` / `lsp_symbols` / `lsp_hover`。
- DAP 工具：`dap_launch` / `dap_stack` / `dap_scopes` / `dap_variables` / `dap_evaluate` / `dap_continue` / `dap_disconnect`。
- 后端按需启动；`dap_disconnect` 释放调试会话。

#### 只读子代理

配置 `subagent` 后，模型可调用 `subagent_readonly` 把探查任务委托给隔离的只读子代理；缺省不注册工具：

```yaml
subagent:
  tools: [read, grep, find, ls]
```

子代理使用独立 runtime 与临时会话，只能读取 / 检索工作区，不能写文件或执行 shell；父级中止会传递到子任务。

#### 检索工具选择

默认装配 fff 工具源：模型看到 `ffgrep` / `fffind`，内置 `grep` / `find` 被同类替换隐藏。用顶层 `tools` 列表控制可见工具：

```yaml
tools:
  - read
  - bash
  - -grep
  - +ffgrep
  - -find
  - +fffind
```

- `+name` 启用、`-name` 禁用、裸名等同启用；按顺序应用，后者覆盖前者。
- 替换工具与被替换工具同时启用时只保留替换工具，并打 warning；被替换工具不会永久消失，禁用替换工具后自动回到可见集。
- 未知工具名只告警，不影响配置加载或启动。
- 想回到内置检索：写 `-ffgrep -fffind`，或编译时关闭 `fff` feature。

### 3. 启动 TUI

TTY 环境下直接运行即可进入 TUI。若本机默认口还没有 Host，会自动拉起一个：

```bash
xylitol
```

自动拉起的 Host 在最后一个 TUI 断开后约 30 秒退出。需要常驻时再显式启动：

```bash
xylitol serve
```

默认监听 `127.0.0.1:18790`。按 Ctrl-C 停止；或 `xylitol serve stop`。`--no-ensure-host` 恢复「未在听即失败」。

Host 首次启动会在 `~/.xylitol/serve.token`（0600）生成随机凭据，并写入
`~/.xylitol/serve.json`（0600）供本机客户端发现；`/rpc` 与 `/healthz` 默认要求
Basic 鉴权。TUI 会自动读取凭据，无需手工配置。不要把凭据复制到环境变量、日志或会话。

### 4. 常用命令

```bash
xylitol tui --list-models    # 列出配置里的模型
xylitol tui --session <id>   # 恢复会话；退出时会提示会话 id
xylitol tui --trust          # 本次运行信任当前项目，加载 .xylitol/ 资源
xylitol print "解释这个仓库的目录结构"   # 一次性输出，不开 TUI
```

TUI 首次进入包含 `.xylitol/` 或 `.agents/skills/` 的项目时，会询问是否信任该项目。选择不信任时，XYlitol 跳过项目本地资源。工具默认允许执行（allow-all）。Trust 门禁只决定项目资源是否加载，不逐个审批工具调用。会话内可用 `/trust` 持久化信任决定。


## 开发

```bash
just setup      # 安装 Git hooks、uv 环境与本地工具
just qa-quick   # 秒级快闸：提交前跑（无编译）
just qa         # 全量门禁：push 前 / 开 PR（含 qa-quick 与编译级慢检查）
just qa-e2e     # 额外跑伪终端（PTY）/tmux 端到端测试
```

仓库的 Python 工具（`scripts/`、`tests/support/`）统一经 `uv run` 执行；解释器版本由根 `pyproject.toml` 的 `requires-python` 决定，`just setup` 会先 `uv sync` 建好 `.venv`。

## 文档

- [AGENTS.md](AGENTS.md) — 仓库约定与操作边界
- [src/AGENTS.md](src/AGENTS.md) — 代码架构单一真值源（SSOT）
- [llmanspec/](llmanspec/) — 行为驱动开发（BDD）规格与规范驱动开发（SDD）变更历史

## 致谢

TUI 引擎（`crates/xylitol-tui`）源自 [pi-tui](https://github.com/earendil-works/pi/tree/main/packages/tui)。它是独立 fork，长期不追平上游。模型服务商的来源标注和显示名等设计参考了 [pi](https://pi.dev)。详见 [NOTICE](NOTICE) 与 [crates/xylitol-tui/NOTICE](crates/xylitol-tui/NOTICE)。

## 许可证

MIT，见 [LICENSE](LICENSE) 与 [NOTICE](NOTICE)。
