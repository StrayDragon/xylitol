# Playbook：规格健康体检（Specs Doctor）

在用户项目中诊断规格覆盖、未绑定规则与反向测试胶水时按本手册执行。

## 第一步：先观察，再下诊断

只读核对三处事实来源：
1. 读取 `llmanspec/config.yaml`：确认 `specs.check_command` 与 `specs.check_dangling_bdd_command` 是否配置。
2. 观察仓库的测试入口目录与运行命令（不预设封闭测试框架）。
3. 运行 `llman-sdd spec unbound` 获取当前未绑定规则清单（SDD 绑定真相仅来自此命令）；若结构校验报出重复 `@req` 编号，运行 `llman-sdd project dedupe-req-ids --dry-run` 预演重编号方案。

## 第二步：正向验证健康度

- 按配置自判正向验收：先运行 `llman-sdd validate --specs --strict`，随后先读 `llmanspec/config.yaml` 的 `specs:` 段：配置了非空 `specs.check_command` 或 `specs.check_dangling_bdd_command` 时，须显式执行对应范围的验收命令（`llman-sdd validate --all --check --strict`、`llman-sdd validate --specs --check --strict`）并保留真实 harness 输出；两者均未配置时执行 `llman-sdd validate --all --strict`（若 `specs.anchors.enabled: true` 再执行 `llman-sdd validate --anchors --strict`），并结合项目自身测试输出作为证据，不得要求用户配置 `specs.check_command` 或臆造通过结论。

## 第三步：Features/Gherkin 反向胶水排查

反向胶水指测试代码中残留了已删除或已改名规格对应的步骤/场景绑定：

1. **已配置 `specs.check_dangling_bdd_command`**：直接以 `llman-sdd validate --specs --check --strict` 的真实输出作为反向证据。
2. **未配置 `specs.check_dangling_bdd_command`**：只做静态观察，列出疑似孤立的步骤绑定候选清单（含文件路径与行号），**停下交由人类裁决**——由人类决定补回规格、删除无用胶水，还是追改实现，不得擅自删测试。

## 输出格式

输出简明体检清单：未绑定规则数、正向 harness 状态、反向胶水候选（含路径与行号）及待人类裁决选项。
