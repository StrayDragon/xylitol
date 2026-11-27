# language: zh-CN
# purpose: 统一 just qa 与 just qa-e2e 验证入口，分工日常满闸与可选 TUI 第 5 层 E2E。
@flow
功能: test-qa-gate

  @req:r1827
  规则: 统一 just qa 满闸
    仓库 须提供 just qa 作为日常与 PR 前的统一验证入口；该入口 须顺序包含：cargo fmt --check、clippy（all-features、-D warnings）、cargo/nextest 全特性测试、显式 crates/xylitol-tui 测试（四层中的 1–3）、cargo doc --no-deps --all-features、doc-test（cargo test --doc --all-features，根包 doctest）、DESIGN token/Palette 一致性检查（qa-check-tui-tokens）、scripts/check_* 入闸校验与执行（qa-check-scripts-wired 与 qa-check-scripts；约定 scripts/check_*.py 或 check-*.py 为非变更闸脚本；其中 check_uncomment 仅执行 uncomment --check --changed-lines，不得改写工作区）、以及 prek run --all-files（prek 仅承担文本/元数据卫生与 commit-msg 规约，cargo 级门禁 不得进 prek）。just check 与 just ci 须作为 just qa 的别名。
    场景: 门禁六道有序门禁
      当 读取 just 的 qa recipe 序列
      那么 qa 串含 fmt 与 lint 与 test

  @req:r1828
  规则: qa-e2e 可选第 5 层
    仓库 须提供 just qa-e2e，其行为 须为先执行 just qa，再执行 just test-tui-e2e（portable-pty 与 tmux 驱动的 #[ignore] 用例）。默认 just qa 不得自动运行第 5 层 E2E，以免缺少 tmux/PTY 环境时整闸失败。
    场景: 门禁端到端追加第五层
      当 读取 just 的 qa recipe 序列
      那么 qa-e2e 在 qa 之后加 test-tui-e2e

  @req:r1829
  规则: 文档指针
    根 AGENTS.md 命令段与 xylitol-dev skill 须写明 just qa 与 just qa-e2e 的分工；TUI 四层方法论仍以 package-tui-testing 与该 skill 的 TUI 验证 reference 为 SSOT，本闸仅统一入口。
    场景: 文档名称门禁拆分
      当 读取 qa 文档指针
      那么 文档写明 qa 与 e2e 分工

  @req:r1830
  规则: scripts-check-convention
    仓库 须约定 scripts/check_*.py（或 check-*.py）为非变更闸脚本且 须经 just qa 的 qa-check-scripts-wired/qa-check-scripts 入闸；cleanup_* 等维护脚本 不得被 just qa 强制执行。
    场景: 校验脚本全部接线
      当 读取非变更闸脚本清单
      那么 非变更闸均经 wiring 接线

  @req:r1831
  规则: session-tree-pty-e2e
    仓库 须在 tests/tui_e2e（portable-pty）提供至少一条产品 Fake 会话树 E2E：双 Esc 开树后屏幕 须含 Search 或 Type to search 类提示，且含 TreeHelp 用途片段（如 fold/unfold 或 filters）；该用例 须为 #[ignore] 并由 just test-tui-e2e-pty（或 qa-e2e）拉取；默认 just qa 不得强制运行之。
    场景: PTY会话树已登记
      当 读取 PTY 会话树用例清单
      那么 会话树 PTY 用例在册

  @req:r1832
  规则: ath12-entry-complexity-gate
    仓库 须经 just qa 的 qa-check-complexity 强制 ath12 入口协调者的函数级复杂度（cccc-rs）；该闸属 justfile 直接调用，不得仅作维护探针。入口名单与阈值数字由架构 AGENTS 体量策略维护，本 req 不得钉具体源文件路径。just complexity MAY 报告更广子树且 不得作为硬失败条件。
    场景: 复杂度门禁单一真源
      当 读取 just 的 qa recipe 序列
      那么 复杂度闸以 cccc-rs 为 SSoT

  场景大纲: 日常门禁执行推进
    假如 门禁处于 <from>，目标为 <target>
    当 执行 <event>
    那么 门禁进入 <to>

    例子:
      | from           | target   | event        | to             |
      | 未启动         | 日常验证 | 执行格式化闸 | 格式已过       |
      | 格式已过       | 日常验证 | 执行静态检查 | 检查已过       |
      | 检查已过       | 日常验证 | 执行测试闸   | 测试已过       |
      | 测试已过       | 日常验证 | 执行文档闸   | 文档已过       |
      | 文档已过       | 日常验证 | 执行脚本闸   | 脚本已过       |
      | 脚本已过       | 日常验证 | 执行文本卫生 | 已收口         |
      | 未启动         | 端到端   | 启动端到端闸 | 端到端格式已过 |
      | 端到端格式已过 | 端到端   | 执行静态检查 | 端到端检查已过 |
      | 端到端检查已过 | 端到端   | 执行测试闸   | 端到端测试已过 |
      | 端到端测试已过 | 端到端   | 执行文档闸   | 端到端文档已过 |
      | 端到端文档已过 | 端到端   | 执行脚本闸   | 端到端脚本已过 |
      | 端到端脚本已过 | 端到端   | 执行文本卫生 | 已收口         |
      | 格式已过       | 日常验证 | 格式化闸失败 | 闸已失败       |
      | 闸已失败       | 日常验证 | 重新启动     | 未启动         |
      | 已收口         | 端到端   | 追加终端用例 | 端到端已过     |
      | 端到端已过     | 端到端   | 结束运行     | 未启动         |
      | 已收口         | 日常验证 | 重新启动     | 未启动         |
