# language: zh-CN
# purpose: 统一 just qa 与 just qa-e2e 验证入口，分工日常满闸与可选 TUI 第 5 层 E2E。
功能: test-qa-gate

  @req:r1827
  规则: 统一 just qa 满闸
    仓库 须提供 just qa 作为日常与 PR 前的统一验证入口，CI 亦只经 just qa 及其拆分 recipe 调用，不得在 workflow 内手工拼装子集；该入口 须依赖快集合 just qa-quick（cargo fmt --check、DESIGN token/Palette 一致性 qa-check-tui-tokens、复杂度硬闸 qa-check-complexity、scripts/check_* 入闸校验与执行 qa-check-scripts-wired 与 qa-check-scripts、spec 结构校验 qa-spec-validate、llmanspec 实例锚点 qa-graph-anchors-root 与 qa-graph-anchors-packages、以及 prek run --all-files），并追加慢集合（clippy all-features 与 -D warnings、cargo/nextest 全特性测试、显式 crates/xylitol-tui 测试即四层中的 1–3、cargo doc --no-deps --all-features、doc-test）。qa 须包含 qa-quick 且不得重复执行其步骤。prek 仅承担文本/元数据卫生与 commit-msg 规约，cargo 级门禁 不得进 prek。qa-quick 的准入只看实测耗时：单步 warm 低于 5 秒且不触发 cargo 编译者进快集合，其余进慢集合。仓库 不得为 qa 提供 check 或 ci 别名。

  @req:r1828
  规则: qa-e2e 可选第 5 层
    仓库 须提供 just qa-e2e，其行为 须为先执行 just qa，再执行 just test-tui-e2e（portable-pty 与 tmux 驱动的 #[ignore] 用例）。默认 just qa 不得自动运行第 5 层 E2E，以免缺少 tmux/PTY 环境时整闸失败。

  @req:r1829
  规则: 文档指针
    根 AGENTS.md 命令段与 xylitol-dev skill 须写明 just qa-quick、just qa 与 just qa-e2e 的分工；TUI 四层方法论仍以 package-tui-testing 与该 skill 的 TUI 验证 reference 为 SSOT，本闸仅统一入口。

  @req:r1830
  规则: scripts-check-convention
    仓库 须约定 scripts/check_*.py（或 check-*.py）为非变更闸脚本且 须经 just qa-quick 的 qa-check-scripts-wired/qa-check-scripts 入闸；cleanup_* 等维护脚本 不得被 just qa 强制执行。仓库 须另设命令收敛闸（scripts/check_command_convergence.py），卡住绕开 justfile 的验证命令：workflow 的 run 块 不得直接调 cargo test/nextest/clippy/doc/build，llmanspec 各实例的 check_command 与 check_dangling_bdd_command 须调 just recipe，包级 justfile 不得重述 workspace 级验证。

  @req:r1831
  规则: session-tree-pty-e2e
    仓库 须在 tests/tui_e2e（portable-pty）提供至少一条产品 Fake 会话树 E2E：双 Esc 开树后屏幕 须含 Search 或 Type to search 类提示，且含 TreeHelp 用途片段（如 fold/unfold 或 filters）；该用例 须为 #[ignore] 并由 just test-tui-e2e-pty（或 qa-e2e）拉取；默认 just qa 不得强制运行之。

  @req:r1832
  规则: ath12-entry-complexity-gate
    仓库 须经 just qa 的 qa-check-complexity 强制 ath12 入口协调者的函数级复杂度（cccc-rs）；该闸属 justfile 直接调用，不得仅作维护探针。入口名单与阈值数字由架构 AGENTS 体量策略维护，本 req 不得钉具体源文件路径。just complexity MAY 报告更广子树且 不得作为硬失败条件。
