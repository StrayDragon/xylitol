# language: zh-CN
# purpose: 通用 ChoicePrompt：单选/多选、Other 自由输入、多题 Tab 混搭（AskQuestion 形态，供 agent_demo / 产品内联槽）。
# 图声明: 本 spec 的图谱只示主干方向，具体行为由单测覆盖。

功能: package-tui-choice-prompt

  @req:r1581
  规则: 单选与多选
    ChoicePrompt 须 支持每题 ChoiceMode::Single（互斥）与 ChoiceMode::Multi（可勾选多项）；提交结果 须 区分单值与多值；Single 行视觉 不得 使用 ●/○ 单选圆点（用 →/反色）。

    # 图声明: 本图只示问卷选择主干方向，具体分支/边界由单测覆盖。
    @state
    场景大纲: 问卷选择流转

      例子:
        | 当前 | 触发 | 目标 |
        | [开始] | 构造问卷 | 题目作答 |
        | 题目作答 | Enter 存答（单题） | [结束:已答] |
        | 题目作答 | Enter 存答（多题非末题） | 题目作答 |
        | 题目作答 | 末题 Enter 存答 | Review 页 |
        | 题目作答 | Tab 聚焦 Other 输入 | Other 输入 |
        | Other 输入 | Enter 存自定义文本 | 题目作答 |
        | Review 页 | Enter 无未答 | [结束:已答] |
        | Review 页 | Enter 有未答 | 跳过确认 |
        | 跳过确认 | 再次 Enter | [结束:跳过] |
        | 跳过确认 | ← 或切题 | 题目作答 |
        | 题目作答 | Esc | [结束:跳过] |
        | Review 页 | Esc | [结束:跳过] |

  @req:r1582
  规则: other-free-text
    当题目 allow_other 为真时 须 提供 Other 选项；用户 须 能经 Tab 聚焦自由输入并在提交中带回自定义文本。
  @req:r1583
  规则: multi-question-tabs
    当问卷含多题时 须 渲染可切换的题目标签与 Submit，且每题可独立为 Single 或 Multi；单题 不得 强制显示多题 Tab 条。
  @req:r1584
  规则: inline-not-overlay
    ChoicePrompt 须 可作为 Component 嵌入宿主布局（如 editor 槽替换）；不得 要求以全屏 Overlay 仪表盘呈现。
  @req:r1585
  规则: cancel
    Esc（tui.select.cancel）须 取消整份问卷并给出 cancelled 结果；不得 静默丢弃无回调。
  @req:r1586
  规则: skip-status
    Esc/Skip 结束时 ChoiceResult.status 须 为 Skipped，且 to_ask_payload_json 须 产出 status=skipped 成功载荷；cancelled 须 仍为真以兼容 Trust deny。
  @req:r1587
  规则: review-unanswered-confirm
    多题 Review 若存在未答题：首次 Enter 须 提示有 tab 未填写且 不得 提交或 skip；同提示下再 Enter 须 以 Skipped 结束；←/切题 须 取消该二次确认。
  @req:r1588
  规则: optional-description
    option.description 须 可选；全部缺省时 不得 打开空的右侧说明栏；有 description 时窄宽在聚焦项下展示、宽屏可右侧说明栏。

# re-review(c2827): 复审结论——本 capability 管辖行为不变；分支内改动为 BDD 场景落地、BDD 测试基建（steps/bindings/驱动旋钮与探针）与可见性再导出（2026-09-28）
