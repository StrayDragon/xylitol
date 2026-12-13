# language: zh-CN
# purpose: crates/xylitol-tui 核心 TUI 引擎 API（Container、PanelRegion、OverlayHandle、可选 image surface）。

功能: package-tui-engine

  @req:r1614
  规则: container-vertical-stack
    xylitol-tui 包 须 提供 Container 组件，持有有序子 Component 列表，按顺序拼接各 child 的 render(width) 行渲染，invalidate 时使所有 child 失效。handle_input 不得 把键盘或粘贴转给 child（焦点路由仍为 TUI/host 职责）。Container 须 暴露 add_child、remove_child 与 clear。
  @req:r1615
  规则: overlay-handle
    TUI::show_overlay 须 返回 OverlayHandle，可 hide（永久移除）、set_hidden / is_hidden（临时）、report is_focused。hide 须 经 focus-restore 状态机恢复焦点（最上层可见 capturing overlay，否则 retarget 后的 pre_focus FocusTarget）。handle 须 仅在 overlay 条目存在时可用（hide 后操作为 no-op）。
  @req:r1616
  规则: overlay-handle-focus-controls
    OverlayHandle 须 暴露 focus 与 unfocus 操作。focus 须 将可见 overlay（含 non_capturing）带到视觉最前并捕获输入。unfocus 须 释放焦点而不 rebuild；unfocus MAY 接受显式 FocusTarget。TUI 须 实现 eligible/blocked/resume overlay focus-restore，并在焦点不在 overlay 上时于 dispatch_event reclaim。
  @req:r1617
  规则: image-surface-optional
    包 不得 要求 Image 组件或完整 terminal_image encode 路径用于主 agent_demo / app-shell 接线。is_image_line（及 width invariant 所需的 minimal helpers）须 保留。未使用的 image encode/UI surface MAY 移除或 feature-gate。
  @req:r1618
  规则: input-listener-pre-focus
    TUI 须 提供 add_input_listener / remove_input_listener；每个 InputEvent 在路由到 focused overlay 或 focused root child 之前 须 按注册顺序调用 listener；任一 listener 返回 Consumed 须 阻止后续 listener 与焦点组件接收该事件。
  @req:r1619
  规则: overlay-focus-restore-sm
    TUI 须 维护 overlay focus-restore 状态 inactive/eligible/blocked；capturing overlay 获焦时 须 进入 eligible；焦点被临时转到非祖先 root/child 时 须 进入 blocked；dispatch_event 在 listener 之后 须 reclaim eligible 或满足条件的 blocked resume；set_focus(None) 在 clear 策略下 须 清除 restore；non_capturing show 与 set_hidden(false) 不得 自动抢焦点。
  @req:r1620
  规则: input-event-mouse
    InputEvent 须 包含 Mouse 变体（携带列/行与按键或移动类别，足以表达 crossterm MouseEvent 语义）；dispatch_event 与 add_input_listener 须 可接收 Mouse；demo/start 事件环 须 能将 crossterm Event::Mouse 映射为 InputEvent::Mouse。    默认路径下 Mouse Moved（或等价无态变移动）不得 强制整帧 do_render / 递增 frame_count；本要求 不得 规定产品折叠点击语义。
  @req:r1946
  规则: pointer-offer-before-focus
    Component 须 提供默认空操作的 set_screen_origin 与 offer_pointer。offer_pointer 收到指针且组件认领时 须 返回 true，未认领 须 返回 false。TUI::dispatch_event 在 listener 之后、焦点 overlay 或焦点根 child 之前 须 对可见 overlay 与根 child 调用 offer_pointer；任一返回 true 须 阻止焦点组件再收到该指针事件。Container 的 offer_pointer 须 按上次 render 各 child 占用的行把屏上事件转给命中的 child。键盘与粘贴 不得 经 offer_pointer 转发。Moved 被 offer_pointer 拒绝时 不得 仅因此强制整帧重绘。

    场景: 分发提供指针块焦点
      假如 根 child 会认领指针且另一组件持有焦点
      当 dispatch_event 收到该指针
      那么 焦点组件收不到该事件
  @req:r1954
  规则: 裁剪后视口叠层
    xylitol-tui 须 在可见帧拼好之后做视口叠层：ApplicationOwned 为 project_frame 与 reproject_frame 之后（含只投影的滚轮帧）；Inline 为 Component::render 之后。视口叠层 须 先按屏格 composite 已登记 overlay（锚点相对终端高宽，不得 blit 到未裁切内容缓冲），再对每个根 Component 调用默认空操作的 overlay_viewport(&self, lines, width, transcript_rows)。overlay_viewport 须 只改已裁切的 lines；transcript_rows 须 为可见 transcript 行数（不含 dock）；默认实现 须 为 no-op。不得 为视口装饰把组件树标为整段 stale。库 copy-notice 仍只发信号（r1640），不得 在引擎内画 Copied 文案。
    场景: 覆盖层视口钉住之后再投影
      假如 ApplicationOwned 已 ingest 长内容且根组件 overlay_viewport 会在可见顶行写标记
      当 只 reproject_frame 且 scroll_top 大于 0
      那么 可见帧顶行含该标记且 ScrollView 内容第 0 行不含

    场景大纲: 可见帧叠层流程

      例子:
        | 当前步骤 | 分支 | 下一步 |
        | [开始] | Inline 路径 | 组件 render |
        | [开始] | ApplicationOwned 路径 | project_frame 或 reproject_frame |
        | 组件 render | 拼出可见帧 | 可见帧 |
        | project_frame 或 reproject_frame | 拼出可见帧 | 可见帧 |
        | 可见帧 | 合成已登记 overlay | overlay 已合成 |
        | overlay 已合成 | 调用 overlay_viewport | 视口装饰已应用 |
        | 视口装饰已应用 | 输出帧 | [结束] |

  @req:r3288
  规则: panel-region-bounds
    xylitol-tui 须提供 PanelRegion 组件，包一个子 Component，按 PanelBounds 约束宽高：宽度 须 clamp 到 min_width/max_width；高度 须 clamp 到 min_height/max_height 与 available rect；内容超出 须按 PanelOverflow 裁剪或滚动；内容不足 须按实际高度收口；rect() 须返回上次渲染矩形。PanelPlacement 须支持 DockLeft/DockRight/FloatLeft/FloatRight；Dock 与 Float 须共用同一套 bounds。OverlayOptions 须支持 max_width/min_height/clip；composite_overlays 须把 overlay 矩形与 clip 求交，只合成 clip 内行；last_screen_rect 须为裁剪后矩形。

    场景: 宽度与高度 clamp
      假如 PanelRegion 的 bounds 为 min_width 24 / max_width 40 / min_height 3 / max_height 10
      当 以宽度 30 渲染内容 20 行
      那么 输出宽度不超过 40 且高度不超过 10 且不少于 3

    场景: overlay clip 求交
      假如 overlay 锚点为 TopRight 且 clip 为 transcript 矩形
      当 composite_overlays 合成
      那么 overlay 只出现在 clip 内且 last_screen_rect 为裁剪后矩形

# re-review(c2826): 复审结论——本 capability 管辖行为不变；分支内改动仅测试基建与可见性再导出（2026-09-28）

# re-review(c2827): 复审结论——本 capability 管辖行为不变；分支内改动为 BDD 场景落地、BDD 测试基建（steps/bindings/驱动旋钮与探针）与可见性再导出（2026-09-28）
