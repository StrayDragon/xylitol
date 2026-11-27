---
name: "llman-sdd-specs-doctor"
description: "在用户项目中诊断规格健康时使用。通用体检：先观察仓库再下诊断。Features/Gherkin 章处理规格与测试绑定的反向缺口。不用于日常提案立项。"
metadata:
  version: "0.11.0"
---

# LLMAN SDD Specs Doctor

在用户项目中诊断规格健康。必须先观察 `llmanspec/config.yaml`、测试入口与源码，再下诊断。不得发明未合入命令，不得把用户 runner 写成封闭枚举。

## 已有命令

| 面 | 命令 |
| --- | --- |
| 正向 + 可选反向 | `llman-sdd validate --check` |
| SDD 需求绑定 | `llman-sdd spec unbound` |
| 结构门 | `llman-sdd validate --specs --strict` |

正向规格步骤有没有 glue，交给项目 `specs.check_command`。SDD 需求绑定只来自 `spec unbound`。

## Features / Gherkin

处理胶水有、规格无的反向缺口。

1. 读 `specs.check_command` 与 `specs.check_dangling_bdd_command`。
2. 已配置 `check_dangling_bdd_command`：跑 `llman-sdd validate --check`，把 `dangling bdd check failed` 当候选。
3. 未配置：观察可执行 feature 树与 step / `name=` 绑定，列出候选。指纹只作线索。
4. 停下等人裁：规格漏了 → `llman-sdd-propose` 补规格；不再需要 → 删胶水，再 rg 绑定函数与调用点。
5. 不得为过测试倒改规格，不得平行注册旧字面。

```mermaid
flowchart TD
  observe[观察 config 与源码] --> gherkin[Features / Gherkin]
  observe --> sdd[spec unbound]
  gherkin --> human{人裁}
  human -->|漏规格| propose[propose]
  human -->|不再需要| delete[删胶水]
```

改场景标题或 GWT 时，在同一 change 内就地改绑定字面。已配置 `check_dangling_bdd_command` 时改完跑 `validate --check`。

> 命令细节用 `llman-sdd <cmd> --help` 查看；命令参考以 CLI 为准，skill 不内嵌命令表。
> 文中“规约”= 本项目 `llmanspec/specs/` 下的 `.feature` 文件；用 `llman-sdd list --specs` / `llman-sdd show <capability>` 查全文。

## Ethics Governance
- `ethics.risk_level`：low——只读写本仓库与 `llmanspec/`，无外发动作；正文另有声明时按正文执行。
- `ethics.prohibited_actions`：违反正文硬约束的动作；用户未明确要求时，不得 push、发 PR 或向外部上传。
- `ethics.required_evidence`：结论必须给出命令输出或文件路径；门禁状态以 `llman-sdd validate` 输出为准。
- `ethics.refusal_contract`：门禁 CRITICAL 未清零时，不得进入下一阶段；自修复达到上限时，报告 blocker。
- `ethics.escalation_policy`：改动 SDD 合约、模板，或执行不可逆动作前，必须先取得用户确认。
