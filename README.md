<div align="center">
  <img src="assets/logo.svg" alt="XYlitol" width="160" height="160"/>

  # XYlitol

  [![](https://img.shields.io/github/actions/workflow/status/straydragon/xylitol/ci.yaml?style=flat-square&logo=github&label=CI)](https://github.com/straydragon/xylitol/actions)
  [![](https://img.shields.io/badge/license-MIT-blue?style=flat-square)](LICENSE)

</div>

---

XYlitol 是一个面向个人开发者的开箱即用 coding agent。

> [!WARNING]
> **预发布阶段（0.0.0-pre）**
> 架构重写进行中：本分支是净土骨架，尚未具备可运行的产品功能。旧实现归档在 `archive/v0-legacy-baseline` 标签与 `../xylitol.maintain` 参考 worktree。

## 心智模型

**Agent Harness = 给 LLM 的操作系统。** 模型像 CPU，`[[ContextEpoch]]` 像易失内存页，Harness 像内核：在 `[[Session]]` 与 `[[Thread]]` 之上负责 `[[Fact]]` 账本（`facts` 表）、`[[EpochRollup]]` 累积沉淀、`[[EpochManifest]]` 不可变清单、资源仪表、崩溃恢复与 `ExecDriver` 执行边界。

面向前沿强模型时，Harness 只**告知能力**（有什么工具、怎么用、有哪些验证手段与资源仪表），不预设多步剧本。`todo` / `workflow` / `self-heal` 一律是可插拔中间件，不写死进内核。

## 结构

```text
crates/
├── xylitol-sdk         T0 契约层：词表、接口、纯数据
├── xylitol-core        事件驱动微内核：[[Fact]] 账本、[[Thread]] 单写者状态机、turn 执行
├── xylitol-storage     SQLite WAL 账本 + BLAKE3/Zstd CAS + Git 影子索引快照
├── xylitol-providers   OpenAI Responses / Anthropic Messages 基类 SDK
├── xylitol-mcp         MCP client + Apps 宿主桥 + 非阻塞 Gateway
├── xylitol-host        组合根与守护进程（唯一依赖 rutis 的 crate）
└── xylitol-cli         唯一用户主入口
app/                    nsh TSX 应用（TUI + Web 同源）
```

依赖方向铁律由 `scripts/check_crate_graph.py` 机械强制，详见根 `AGENTS.md`。

## 开发

```bash
just setup        # python env + git hooks
just qa-quick     # 秒级快闸
just qa           # 全量门禁（CI 只调这一个）
```

行为契约真源在 `llmanspec/specs/`，用 `llman-sdd validate --specs --strict` 校验。
