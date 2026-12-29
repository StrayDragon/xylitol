# Playbook：规格压缩与裸规则压降（Specs Compact）

当 `llman-sdd spec unbound` 或 `llman-sdd review` 报出较多无嵌套可执行场景的裸 `规则:`，或规格出现冗余拆分时，按本手册处理。

## 压降步骤

1. **摸底盘点**：运行 `llman-sdd spec unbound` 与 `llman-sdd review`（无旗标调用查看全局人审检查点）定位裸规则与重复条目。
2. **分类处置**：
   - **可程序化验证**：使用 `llman-sdd spec add-scenario` 补齐嵌套 `场景:` 并绑定测试。
   - **适合图谱表达**：仅对符合 `../references/graph-hygiene.md` 准入判据的核心决策面，参照 `../references/graph-dsl.md` 转为 0 步图大纲（`@state`/`@flow`/`@decision_table`）；不以覆盖率为由强建图或强转 GWT。
   - **语义重复或已过时**：先向人类确认合并或退役方案，经确认后再清理，不得私自删掉仍生效的行为承诺。
3. **验证收尾**：在特性分支上先运行 `llman-sdd validate --specs --strict`，随后先读 `llmanspec/config.yaml` 的 `specs:` 段：配置了非空 `specs.check_command` 或 `specs.check_dangling_bdd_command` 时，须显式执行对应范围的验收命令（`llman-sdd validate --all --check --strict`、`llman-sdd validate --specs --check --strict`）并保留真实 harness 输出；两者均未配置时执行 `llman-sdd validate --all --strict`（若 `specs.anchors.enabled: true` 再执行 `llman-sdd validate --anchors --strict`），并结合项目自身测试输出作为证据，确认无回归且未引入反向胶水。
