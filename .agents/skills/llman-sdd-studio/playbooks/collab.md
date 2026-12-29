# Playbook：Studio 协商与评论修订（Collab）

收到 Studio 导出的 Prompt、草稿 ID 或审阅评论时，按本手册协作。严禁在默认分支静默改写 `llmanspec/specs/`。

## 协商流程

1. **发现与核验草稿**：
   - 未给出 `<draft-id>` 时先运行 `llman-sdd studio state list` 定位本地草稿（若客户端已接入 MCP，也可通过 `llman-sdd studio mcp --print-config` 配置的 5 个协商工具读取与回复）。
   - `llman-sdd studio diff <draft-id>` 查看人类在画布上的变更。
   - `llman-sdd studio validate <draft-id>` 校验草稿语法与拓扑。
2. **可行性评估与评论回执**：
   - 对照代码库与 `llmanspec/theorems/` 评估草稿是否可执行、是否与硬不变量冲突。
   - 若某条修改不可达或缺少前置条件，通过位置参数回复评论（不强行覆盖）：
     `llman-sdd studio comment reply <draft-id> <comment-id> --body "<结构化不可达原因与备选方案>"`
3. **草稿修订与三出口落地**：
   - 回写草稿修订时传入结构化操作文件（或 stdin JSON）：
     `llman-sdd studio revise <draft-id> --file <ops.json> --rationale "<修订原因>"`
     合法 `op` 类型：`add_state` / `remove_state` / `rename_state` / `add_transition` / `remove_transition` / `update_transition`。
   - 确认落盘走三条合规出口之一：① 已在特性分支上直接 `llman-sdd studio apply <draft-id>`（先 `--dry-run` 预演）并提交；③ 仅回写修订草稿待人类确认后再合并。
