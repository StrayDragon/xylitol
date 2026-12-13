# language: zh-CN
# purpose: 通用 ExpandableOutput：max-height 视口、earlier/more 提示、流式贴尾（供工具/bash 详情）。

功能: package-tui-expandable-output

  @req:r1621
  规则: 可展开输出接口
    包 须 提供 ExpandableOutput 与 render_expandable_output；选项 须 含 max_preview_lines、TruncateFrom（Tail 或 Head）、expand_hint、fold_hint；不得 依赖主 crate xylitol。本规则兼作 ExpandableOutput capability 主干入口；图只示展开/折叠主干，具体分支由 r1622–r1625 与单测覆盖。

    场景大纲: 展开与折叠状态推进

      例子:
        | 当前 | 触发 | 目标 | 条件 |
        | 折叠尾贴 | 展开 | 展开 | — |
        | 折叠头贴 | 展开 | 展开 | — |
        | 展开 | 折叠 | 折叠尾贴 | — |
        | 展开 | 折叠且来源为 Head | 折叠头贴 | — |
        | 折叠尾贴 | 流式追加 | 折叠尾贴 | — |
        | 折叠头贴 | 流式追加 | 折叠头贴 | — |
        | 展开 | 流式追加 | 展开 | — |
        | 折叠尾贴 | 文本清空 | 空文本 | 来源 Tail |
        | 折叠头贴 | 文本清空 | 空文本 | 来源 Head |
        | 空文本 | 追加文本 | 折叠尾贴 | 来源 Tail |
        | 空文本 | 追加文本 | 折叠头贴 | 来源 Head |
  @req:r1622
  规则: collapsed-tail-hint
    当 collapsed 且跳过行数大于 0 时 Tail 与 Head 模式 须 均在可见窗口之下（块尾）渲染 dim 提示（Tail：earlier lines；Head：more lines；均含 expand_hint）；不得 把提示插在工具头行/首条可见正文之上。
  @req:r1623
  规则: streaming-stick-tail
    流式追加文本时 collapsed Tail 视口 须 继续显示最新视觉行；expanded 须 显示全文且无 earlier 提示；expanded 且内容视觉行数超过 max_preview_lines 时 须 在块尾渲染 dim 折叠提示行（`... (expanded, {fold_hint})`），内容未超上限或文本为空时 不得 渲染该行。

  @req:r1624
  规则: head-more-hint
    当 TruncateFrom::Head 且 collapsed 并跳过行数大于 0 时，须 在可见首部之下渲染 dim 的 more lines 提示（含 expand_hint）；不得 把该提示放在首部之上冒充 Tail。
  @req:r1625
  规则: zero-width-safe
    ExpandableOutput 在 width 为 0 或 1、或文本为空时 须 安全返回（空或有界行）；不得 panic。

# re-review(c2827): 复审结论——本 capability 管辖行为不变；分支内改动为 BDD 场景落地、BDD 测试基建（steps/bindings/驱动旋钮与探针）与可见性再导出（2026-09-28）
