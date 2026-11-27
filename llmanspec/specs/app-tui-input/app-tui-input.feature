# language: zh-CN
# purpose: Editor 操作区、取消/退出键位、steer 与 follow-up、信任后 yolo。

功能: app-tui-input

  @req:r1283
  规则: editor-operation-zone
    输入区 须使用 xylitol-tui Editor，并保留上下边框作为操作区边界；选择器打开时 须替换 editor 槽而非画到内容顶部。

    场景: 选择器替换编辑器槽不内容顶部
      当 以主机泵在 idle 提交 "/model"
      那么 选择器替换贴底 editor 槽且 footer 仍为末行
  @req:r1294
  规则: cancel-and-ctrl-c
    流式、agent 忙碌或 bang（!/!!）忙碌且无 overlay 时，Esc 与 Ctrl+C（app.clear）须同语义调用 Driver::abort（或等价 pending abort latch）且 不得退出 TUI；有 overlay 时 Ctrl+C 须先关槽且 不得 abort。idle 且无 overlay 时：编辑器非空 Ctrl+C 须清空输入；编辑器为空 Ctrl+C 须退出 TUI。

    场景: 忙碌中止与空闲退出键无头
      当 以主机泵开启忙碌流并按下 Esc
      那么 abort 计一次且未退出且回到可输入 idle
      当 再次开启忙碌流并按下 Ctrl+C
      那么 abort 同语义计两次且未退出
      当 打开样例树槽后按下 Ctrl+C
      那么 树槽关闭且未退出且未新增 abort
      当 编辑器输入草稿后按下 Ctrl+C
      那么 编辑器被清空且未退出且未新增 abort
      当 清空编辑器再按下 Ctrl+C
      那么 会话请求退出

    场景大纲: 取消键裁决表
      假如 overlay 为 "<overlay>" 且编辑器为 "<editor>" 且会话为 "<phase>"
      当 按下 "<key>"
      那么 裁决为 "<verdict>"

      例子:
        | overlay | editor | phase | key    | verdict          |
        | 无      | 任意   | 忙碌  | Esc    | abort 且不退出   |
        | 无      | 任意   | 忙碌  | Ctrl+C | abort 且不退出   |
        | 有      | 任意   | 任意  | Ctrl+C | 先关槽且不 abort |
        | 无      | 非空   | idle  | Ctrl+C | 清空编辑器       |
        | 无      | 空     | idle  | Ctrl+C | 请求退出         |

    @flow
    场景大纲: 取消键分流推进
      假如 输入处理处于 <from> 且守卫为 <guard>
      当 按下 <event>
      那么 进入 <to>

      例子:
        | from     | event  | to       | guard            |
        | 按键入口 | 判定忙碌 | 忙碌分流 | 会话忙碌         |
        | 按键入口 | 判定忙碌 | 空闲分流 | 会话 idle        |
        | 忙碌分流 | 判定槽位 | 忙碌分流 | help 已打开      |
        | 忙碌分流 | 判定槽位 | 忙碌分流 | overlay 已打开   |
        | 忙碌分流 | 取消键   | 锁存中止 | Esc              |
        | 忙碌分流 | 取消键   | 锁存中止 | Ctrl+C           |
        | 锁存中止 | 派发     | 中止派发 | abort 已锁存     |
        | 空闲分流 | 判定帮助 | 关闭帮助 | help 已打开      |
        | 空闲分流 | 判定槽位 | 关闭槽位 | overlay 已打开   |
        | 空闲分流 | 判定草稿 | 清空草稿 | 编辑器非空       |
        | 空闲分流 | 判定草稿 | 请求退出 | 编辑器为空       |
        | 关闭帮助 | 结束     | 按键入口 | 未请求退出       |
        | 关闭槽位 | 结束     | 按键入口 | 未锁存 abort     |
        | 清空草稿 | 结束     | 按键入口 | 未请求退出       |

  @req:r1305
  规则: steer-and-followup-keys
    agent 忙碌时普通 Enter 须将当前输入作为 steer 入队；Alt+Enter 须将当前输入作为 follow-up 入队（等待当前 agent loop 全部完成后再执行）。

    场景: 忙碌回车改向Alt回车追问无头
      当 以主机泵开启忙碌流并输入 nudge 后按 Enter
      那么 steer 收到 nudge 且未发起第二次 run
      当 输入 later 并按 Alt+Enter
      那么 follow_up 收到 later 且未发起第二次 run
  @req:r1314
  规则: yolo-after-trust
    在项目已信任前提下，TUI 不得实现逐工具审批确认流程；工具默认执行；须保留 hook 扩展点供日后追加策略。
    场景: yolo切换之后信任
      假如 注册匹配 bash 的 before 拒绝 hook
      当 运行 AgentRuntime 触发 bash
      那么 tool-error 回写且未执行

  @req:r1321
  规则: double-esc-session-tree
    空编辑器下双 Esc（时间窗与 demo 一致）须打开会话树；树打开时 Esc 须关闭树并还原 editor 槽。

    场景: 双击Esc打开树Esc恢复编辑器
      当 以主机泵挂载样例树数据后空编辑器双 Esc
      那么 会话树槽打开且经驱动取活树
      当 再按一次 Esc
      那么 树关闭且回到编辑器槽
  @req:r1322
  规则: demo-steer-preserves-turn
    agent_demo 在 steer 入队时 须将 steer 文本写入 transcript（可带 [steer] 标记）并可挂到会话活树；不得调用会清空 scheduled_actions/pending_events 的新一轮 queue_simulated_turn 入口来「顶替」当前忙碌轮。
    场景: 改向保留于誊本
      当 以主机泵注入 connecting 资源快照后提交 bang 命令 "!echo hi"
      那么 键入与提交未被拒且 bash 收到命令体

  @req:r1323
  规则: demo-bash-prefix-border
    agent_demo 中当编辑器文本 trim 后以 ! 开头时，Editor 操作区边框 须切换为 bash 强调色（对齐 DESIGN success 前景）；去掉 ! 前缀后 须恢复默认 muted 边框。
    场景: bang前缀单一块
      当 以主机泵在 idle 提交 bang 命令
      那么 execute_bash 收到命令体且未调用 run

  @req:r1324
  规则: demo-external-editor-stub
    agent_demo 须将 Ctrl+G 绑定为外部编辑器原型：记录调用并写入系统提示；不得在 harness 路径强制 spawn 真实 $EDITOR；MAY 向编辑器追加 stub 标记以演示往返。
    场景: 外部编辑器和弦键已记录
      当 以主机泵在无编辑器环境变量下输入草稿后按 Ctrl+G
      那么 系统提示写入且草稿保留且未 spawn 真实编辑器

  场景大纲: CtrlC优先级裁决矩阵
    假如 帮助层打开为 <help>，槽为覆盖层为 <overlay>，编辑器文本非空为 <draft>，agent 忙碌为 <busy>
    当 按下 Ctrl+C
    那么 动作依次为 <action>

    例子:
      | help | overlay | draft | busy | action       |
      | 是   | 否      | 否    | 否   | 关闭帮助层   |
      | 否   | 是      | 否    | 否   | 关闭槽       |
      | 否   | 否      | 是    | 否   | 清空编辑器   |
      | 否   | 否      | 否    | 是   | 中止且不退出 |
      | 否   | 否      | 是    | 是   | 中止且不退出 |
      | 否   | 否      | 否    | 否   | 请求退出     |

  @req:r1284
  规则: product-host-key-wiring
    产品 HostSession 须在 agent 忙碌且会话树关闭时将普通 Enter 映射为 Command::Steer、Alt+Enter 映射为 Command::FollowUp（经 dispatch）；忙碌时 Esc 须调用 Driver::abort 并 Command::ClearQueue(steer=true, follow_up=false)；不得在忙碌 Esc 时打开 c491 stub 树。

    场景: 忙碌Esc中止清除改向无树无头
      当 以主机泵开启忙碌流并按下 Esc
      那么 abort 计一次且清队为 steer 不清 follow_up
      并且 会话树未打开
  @req:r1285
  规则: product-queue-fixed-zone
    产品 TUI 在 steer/follow-up 队列非空时 须在 scrollback 与 status 之间以 muted 色渲染逐条队列行及点击取回提示（不得写组合键名，见 app-tui-mouse-actions echo-without-key-names；实现为 queue strip）；steer 与 follow-up 须分组渲染，Steering 组在上、Follow-up 组在下；每条排队消息 须独占一行，行首以 muted 分隔符与 muted 组标签（`Steering` / `Follow-up`）标识所属分组，不得带组内序号或组深度计数；每条正文 须截断为单行（超宽以省略号结尾），不得换行占用多行；行首分隔符须与末尾取回提示行左侧同位，组标签定宽补齐，使各行正文起点与提示行同属一个左侧对齐面；固定区高度 须随队列条数增长，不得隐藏排队行。不得将排队内容写成 scrollback System [steer]/[follow-up] 墙；不得在 footer/status 另加队列计数徽章（如 `q:sN|fM`）。点击某一队列行 须只将该条正文还原进 editor（覆盖当前草稿）并移除该条；app.message.dequeue（默认 Alt+Up）须按后进先出逐条还原最近入队的一条并覆盖当前草稿。排队消息（插话与续跑）须在下一拍内全部交付 Host 队列，产品端不得在本地持有待跑的排队消息；装配门禁期间插话须在下一拍作为 steer 交付、续跑须作为 follow-up 交付，产品端不得把首条纯文本提交扣在本地当根提交。队头一轮正文输出期间，尚未到 step 边界的插话行须留在 Steering 组，续跑行留在 Follow-up 组，不得把后续插话改画成 Follow-up。带 MCP 附件的提交仍可在门禁释放前本地扣住，释放后以带上下文的根提交起轮。中止与队列取回仍可取消尚未起轮的队列行。Host 深度校准按 FIFO 消退 steer 行时，被裁掉的正文须保留到随后的用户消息注入，注入时退役对应队列行并写入 transcript，不得因正文相同而吞掉第二次提问。产品 TUI 须跟随 Host 事件带：无论回合是否由本端发起，AgentStart 须进入忙碌、AgentEnd 须回到空闲，Host 串接的续跑轮次须进入 transcript 并消退对应队列行，Esc 抑制只覆盖被取消的那一轮。经 attach/Remote 时，入队后的 drain_pending 不得用空队列深度把已画条文案清掉；校准 须只按 Host 真实深度 FIFO 消退。

    场景: 队列条带渲染与点击恢复
      当 以主机泵忙碌插队后渲染队列条并点击队列条
      那么 队列条含插队文本且队列文本还原进编辑器

    场景: 多条排队逐条铺开
      当 以主机泵忙碌连续插队两条 steer 后渲染队列条
      那么 队列条两条 Steering 行各含一条正文且不带组内序号

    场景: 门禁期间入队不本地扣住
      假如 装配门禁期先后插话 t1 并续跑 t2
      当 门禁释放后忙碌插队 steer t3 与 follow-up t4 并推进主机泵
      那么 t1 以 steer 先交付且 t2 以 follow-up 随后交付
      并且 Host 串接的轮次全部进入 transcript 且队列条清空
  @req:r1286
  规则: product-queue-uplink
    当 steer/follow-up 从队列注入 agent history 时，runtime 须发射 MessageStart/MessageEnd（role=user，带 message）；产品 bridge 须将其提交为 scrollback UiEntry::User（与 idle 提交同形）；queue strip 随 QueueUpdate 消退后用户文本 须仍留在 transcript；不得仅在 strip 闪现后丢失。即使用户连续两次提交相同正文（idle 后再 busy 插话，或两轮根提交），transcript 须出现两条用户气泡，不得因正文相同而吞掉第二次提问。

    场景: 同一文本两次两用户冒泡
      当 经事件流注入两条相同正文的用户消息
      那么 transcript 出现两条独立用户气泡
  @req:r1287
  规则: product-editor-send-history
    产品 Host 在 idle 提交、busy steer、busy follow-up 发送用户文本时 须调用 Editor::add_to_history（跳过空串与连续重复）；同一 TUI session 内 须能在 editor 空或已在浏览态时用 ↑/↓ 召回这些文本（委托包 ed05）；启动与切 session 时 MAY 从 session store 只读装载用户发送历史种子（见 ati41），不得要求把 editor 浏览态本身做成独立持久化文件。

    场景: 发送历史召回带方向键向上
      当 以主机泵提交两条不同文本后按上方向键
      那么 编辑器召回最近一条已发送文本
  @req:r1316
  规则: editor-history-session-seed
    纯 new session（含 /session-new）启动时，产品 Host 须在当前 cwd 下按 mtime 取最近 N 个其它已持久化 session（N 来自配置 tui.editor_history_seed_sessions，缺省 1），抽取其中 user 角色正文（跳过 trim 后以 / 开头的行），按较旧 session 先、会话内时间序调用 add_to_history，使 ↑ 先召回全局最近一条；恢复或切换到已有 session 时 须仅用该 session 的 user 正文替换 editor 发送历史缓冲；不得写入 assistant/tool/thinking；不得改 transcript 或会话树；cwd 比较 须与 resume Current scope 的 cwd_matches 同口径。
    场景: 历史种子来自上一会话
      假如 session 含 bang bashExecution（Message 内）与 compaction 条目且未 exclude
      当 run_with_id 播种 history
      那么 history 含折叠后的 bash/摘要上下文而非空跳过

  @req:r1288
  规则: product-abort-resumable
    产品 TUI 在用户 Esc abort 当前流之后 须回到可提交 idle（follow-up restore 语义不变）；不得让后续用户输入持续产生粘性 aborted Error 而无法继续对话。

    场景: 中止然后再提交运行再次无头
      当 以主机泵开启忙碌流并按下 Esc 后收流关闭
      那么 turn 不再活跃且 abort 已计一次
      当 输入 second 并按 Enter
      那么 turn 收到 second 且无粘性 aborted 错误
  @req:r1289
  规则: product-bash-prefix-border
    产品 TUI 中当编辑器文本 trim 后以 ! 或 !! 开头时，Editor 操作区边框 须切换为 bash 强调色（对齐 DESIGN success 前景）；去掉该前缀后 须恢复当前 thinking level 边框（atc17），不得在已接线 thinking 边框后仍用 muted 覆盖。

    场景: bang前缀切换编辑器边框
      当 以 ! 前缀与无前缀分别设置编辑器文本并渲染
      那么 操作区边框形态随前缀切换
  @req:r1290
  规则: product-idle-bang-execute
    产品 idle 且会话树关闭时，Enter 提交以 ! 或 !! 开头的非空命令 须经 dispatch 调用 Command::Bash，不得调用 Driver::run；!! 前缀 须设置 exclude_from_context=true，单 ! 为 false；命令体为空时 须提示且 不得执行。

    场景: 空闲bang执行不运行无头
      当 以主机泵在 idle 提交 bang 命令
      那么 execute_bash 收到命令体且未调用 run
      当 提交双感叹号命令
      那么 exclude_from_context 为真
      当 提交空命令体的感叹号
      那么 有提示且未执行 bash 且未调用 run
  @req:r1291
  规则: product-external-editor
    产品 Host 须将 Ctrl+G 绑定为外部编辑器入口：交互 TTY 且已配置非空 $VISUAL 或 $EDITOR 时 须经 xylitol_tui::TUI::with_terminal_suspended（或等价）挂起终端、写入 tempfile、spawn 该编辑器、成功退出后把文件内容写回 Editor；harness / 非 TTY / 测试路径 不得 spawn 真实编辑器（保持 stub：系统提示与可选 stub 标记）；未配置 $VISUAL 与 $EDITOR、tempfile/spawn/读回失败、或编辑器非零退出时 不得 panic，须向 scrollback 追加 UiEntry::Error 短行并保留原 Editor 文本；不得静默默认 nano/notepad；不得在 crates/xylitol-tui 内实现 $EDITOR/tempfile/spawn（包仅提供 with_terminal_suspended）。

    场景: Ctrl桩无编辑器环境变量
      当 以主机泵在无编辑器环境变量下输入草稿后按 Ctrl+G
      那么 系统提示写入且草稿保留且未 spawn 真实编辑器
  @req:r1292
  规则: editor-slot-machine-live-tree
    产品 TUI 须以显式 EditorSlot（至少含 Editor 与 Tree；MAY 含 Plate/Settings/Choice）互斥替换 editor 槽；打开任一非 Editor 槽时 须替换贴底 editor 区而非画到 scrollback 顶部；Esc 须优先关闭当前槽并还原 Editor；忙碌时 Esc 须仍 abort（ati10）且 不得打开 Tree；Tree 槽 须由 Driver MessageHistory 活树驱动（见 app-tui-session-tree），不得再冻结为仅假树 stub。

    场景: 树槽驱动按在线Driver树
      当 以主机泵挂载样例树数据后空编辑器双 Esc
      并且 渲染当前主机帧
      那么 树槽渲染样例节点且替换贴底编辑区
  @req:r1293
  规则: bang-esc-aborts
    产品 TUI 在交互 !/!! bash 执行期间 须视为忙碌：Esc 须调用 Driver::abort 以取消该 bash（进程树按 c660）；host 不得在 drain_pending 内独占 await bash 以致无法读键盘；取消后 须回到可输入 idle。

    场景: bangEsc中止挂起bash无头
      当 以主机泵提交挂起 bang 并经输入流注入 Esc
      那么 abort 到达驱动且 Bash 块为 cancelled 且回到 idle
      并且 无 agent 的 Aborted 滚动提示
  @req:r1295
  规则: bang-busy-hard-reject
    产品 TUI 在交互 bang 仍 busy（bash_active）时，用户再次 Enter 提交 ! 或 !! 命令 须硬拒绝：须向用户给出简短提示、须恢复编辑器文本（或等价保留命令体）、不得调用第二次 Command::Bash、不得排队第二 bang；忙碌时非 bang 前缀文本 须仍按既有 steer 规则处理。

    场景: bash活动第二次bang硬拒绝无头
      当 以主机泵令 bash 执行中并提交第二条 bang
      那么 有硬拒提示且编辑器保留命令体
      并且 未发起第二次 execute_bash 且未排队
  @req:r1296
  规则: model-picker-slot
    产品 TUI 无参 /model 须以 EditorSlot（Models 或等价）替换贴底 editor 区展示可用模型 SelectList；支持过滤（fuzzy 或包 API）；↑↓ 选模型；可调模型 ←→ 与槽内 Shift+Tab 在焦点模型声明的 thinking_levels 上选档（wide 铺档名 / narrow 单档标签 / 无思考或仅不可调 off 显示 —）；Enter 选定 → SetModel + thinking（可调默认配置列表末项，不可调为 off）并关槽还原 editor；Esc 取消关槽且 不得改模型或 thinking；busy 时 须仍可打开列表（与 atm1/atm16 Allow 一致；选定仍走既有 NextTurn 语义）；不得居中 overlay 主路径；不得在产品全局键位注册 thinking cycle；不得把未在该模型 thinking_levels 声明的档名当成可选项。

    场景: 模型选择器槽Esc无变更
      当 以主机泵在 idle 提交 "/model"
      那么 模型列表槽打开且经驱动取可用模型
      当 关闭当前槽
      那么 回到编辑器槽且未提交模型变更
  @req:r1298
  规则: model-arg-completion
    产品 Editor 须经包 CompletionSource 注册 SlashArgCompletionSource（命令 model，默认 不得 with_bare_command）与 SlashCommandSource（至少 exit/model）；键入 /model 加空格（及可选前缀）时 须弹出模型 id 补全（catalog 来自 available_models）；Tab/Enter 选定 须将 id 写入 editor；Esc 关 popup 不得调用 SetModel；无参 /model Enter 仍 须走 c630 OpenModels 槽，不得被 arg Source 抢走。

    场景: 模型参数弹出层与应用
      假如 驱动可用模型含 test-model
      当 在编辑器键入 "/model "
      那么 弹出模型补全且 Tab 写入模型 id

    场景: 模型参数Esc无SetModel
      假如 驱动可用模型含 test-model
      当 在编辑器键入 "/model " 并按 Esc
      那么 补全关闭且未调用换模
  @req:r1297
  规则: session-tree-filter-keys
    产品 TUI 在 EditorSlot::Tree 打开时：Ctrl+D 须将 FilterMode 设为 default；Ctrl+T / Ctrl+U / Ctrl+L / Ctrl+A 须在对应模式（no-tools / user-only / labeled-only / all）与 default 之间 toggle；Ctrl+O 须按 default→no-tools→user-only→labeled-only→all 循环；Ctrl+Shift+O（或等价 cycleBackward）须反向循环（见 ati26）；上述键 须优先于关树时的 thinking（Ctrl+T）与工具视口（Ctrl+O）；增量搜索键入 须交给包 TreeSelector；有搜索串时 Esc 须先清搜索再关树（既有 ati5 语义保留）。

    场景: 会话树过滤键无头
      当 打开样例会话树并挂载交互面
      当 在树槽按下和弦 "Ctrl+U"
      那么 树过滤模式为 "user-only"
      并且 思考折叠默认态未被树槽过滤键触碰
      当 在树槽按下和弦 "Ctrl+A"
      那么 树过滤模式为 "all"
  @req:r1299
  规则: session-tree-fold-keys
    产品 TUI 在 EditorSlot::Tree 时 须把 ctrl+left、alt+left、ctrl+right、alt+right 交给包 TreeSelector（fold/unfold 或分支跳转）；不得在 Editor 槽把这些键误当成 editor 光标词跳；树关时这些键保持既有 Editor/其它语义。

    场景: 会话树折叠键无头
      当 打开样例会话树并挂载交互面
      当 选中节点 "p1" 再收到和弦 "Ctrl+Left"
      那么 该节点子会话行被收起
      当 选中节点 "p1" 再收到和弦 "Alt+Right"
      那么 该节点子会话行重新展开
  @req:r1300
  规则: session-tree-fork-key
    产品 TUI 在 EditorSlot::Tree 打开时 Shift+F 须触发产品会话 fork 流程（见 app-tui-session-tree ast10）；不得在 Editor 槽把 Shift+F 误当成普通输入；树关时 Shift+F 保持既有语义（若无则 noop）。

    场景: 会话树分叉键无头
      当 打开样例会话树并挂载交互面
      当 选中节点 "root" 再收到和弦 "Shift+F"
      那么 fork 请求交给主机且编辑器未收到字面输入
  @req:r1301
  规则: session-tree-cycle-backward
    产品 TUI 在 EditorSlot::Tree 打开时 Ctrl+Shift+O（或 KeybindingsManager 解析到的 cycleBackward 等价和弦）须按 all→labeled-only→user-only→no-tools→default 方向循环 FilterMode；须优先于关树时的其它 Ctrl+O 语义；Ctrl+O 正向循环（ati22）保持不变。

    场景: 会话树循环向后键无头
      当 打开样例会话树并挂载交互面
      当 在树槽按下和弦 "Ctrl+Shift+O"
      那么 树过滤模式为 "all"
      当 在树槽按下和弦 "Ctrl+Shift+O"
      那么 树过滤模式为 "labeled-only"
  @req:r1302
  规则: session-tree-label-keys
    产品 TUI 在 EditorSlot::Tree 时 Shift+L 须打开 label 编辑（非向 editor 写入字面 L）；Shift+T 须切换 annotation 时间戳显示；label 编辑中 Esc 须取消编辑且 不得关树；树关时 Shift+L/T 保持既有语义。

    场景: 会话树标签键无头
      当 打开样例会话树并挂载交互面
      当 选中节点 "root" 再收到和弦 "Shift+L"
      那么 标签编辑在树内打开且编辑器未收到字面输入
      当 在树槽按下和弦 "Esc"
      那么 树仍开着且无标签写入动作排入
  @req:r1303
  规则: slash-session-tree-fork-keys
    产品 TUI idle 且 Editor 槽时 Enter 提交 /session-tree 或 /session-fork 须走 PendingSlash（非向 agent 当普通 prompt）；树已开时 /session-tree 再提交 不得重复破坏既有槽（可 noop 或刷新）；busy 时 不得开树或 fork；/tree 与 /fork 不得再进入上述 PendingSlash 路径。

    场景: 斜杠会话树待处理不提示词无头
      当 以主机泵在 idle 提交斜杠 session-tree
      那么 会话树打开且未作为 prompt 调用 run
      当 开启忙碌流再提交斜杠 session-tree
      那么 树未重复打开
      当 在 idle 提交斜杠 tree
      那么 无该动词路径且未开树且未调用 run
  @req:r1306
  规则: input-bdd-guardrails
    产品 TUI 输入面关键行为 须可由 rstest-bdd 场景固定：忙碌 Esc abort 与迟到 Xy 不复活；bang Esc 取消与 suppress_idle_esc 后第二 bang 仍可 abort；overlay Esc 先关槽且忙碌无 overlay 时 Esc 不得开树；忙碌 Enter/Alt+Enter/Alt+Up 与 Command::Steer/FollowUp/ClearQueue 契约。实现可复用 HostSession+ScriptedDriver+HostEvent 注入，不得为 BDD 另造第二套副作用泵。

    场景: bangEsc然后第二次bang仍可中止无头
      当 以主机泵提交挂起 bang 并注入 Esc 加积压 Esc
      当 再提交第二条挂起 bang 并注入 Esc
      那么 第二次 bang 仍可被 Esc 中止且块为 cancelled
  @req:r1307
  规则: abort-latch-suppresses-xy
    产品 TUI 在 agent 忙碌且无 overlay 时按 Esc/Ctrl+C 须在同一步进内臂装流抑制并保留 pending_abort 供 drain_pending 调用 Driver::abort；在 drain 完成前注入的迟到 Xy（ThinkingDelta / TextDelta / 会提交正文的 AgentEnd）不得经 apply_xy_event 复活 busy 或写出 assistant 正文；note_user_abort 仍 须清空流式缓冲；Driver::abort 须仍被调用；下一轮 submit 须可正常开始；bang Esc 路径 须走取消语义（无 suppress），不得与 agent abort 文案混用（ath r1242/r1280 并入）。

    场景: 中止闩锁抑制迟到Xy无头
      当 以主机泵开启忙碌流注入正文增量后按下 Esc 再注入迟到增量
      那么 已流式正文保留且迟到增量不出现
      并且 abort 计一次且滚动提示为 aborted 语义
  @req:r1317
  规则: abort-keeps-partial
    产品 TUI 在 agent 流式中用户 abort（Esc 或 busy Ctrl+C）时 须将已累积的 streaming thinking/text flush 为正式 scrollback 条目，并追加 abort 脚注（Operation aborted 或文档化等价文案）；不得清空已上行可见正文而仅保留 System Aborted。Bang abort 仍走 ati19/(cancelled)，本要求不适用。迟到 Xy 抑制仍遵循 ati31。

    场景: 中止刷出部分带脚注
      当 以主机泵开启含正文的忙碌流并在首个增量后 abort 并渲染
      那么 partial 正文留驻 scrollback 且含 aborted 语义脚注
  @req:r1308
  规则: busy-bang-prefix-policy
    产品 TUI 在 agent 忙碌（run_active / phase Busy）且非 bash_active 时，用户 Enter 提交以 ! 或 !! 开头的文本 须硬拒绝（提示 + 保留编辑器文本），不得将该字面量作为 Command::Steer 入队；bash_active 时第二 bang 硬拒绝仍遵循 ati20。

    场景: agent忙碌bang前缀硬拒绝无头
      当 以主机泵开启忙碌流并提交 bang 前缀文本
      那么 有硬拒提示且编辑器保留文本
      并且 未入 steer 且未调用 execute_bash
  @req:r1304
  规则: session-resume-panel-keys
    产品 TUI 在 EditorSlot::SessionResume 打开时：Tab 须切换 scope Current/All；Ctrl+S（或键位表等价）须循环 Sort Threaded/Recent/Fuzzy；Ctrl+N 须切换 Name All/Named；Ctrl+P 须切换 path 显示；Ctrl+U（或键位表 app.session.toggleId）须切换会话行完整 session id 列显隐（默认隐藏）；Ctrl+R 须进入选中项 rename（Esc 取消 rename 不得改名）；Ctrl+D 须进入删除确认（Enter 确认 / Esc 取消）；Threaded 下 ctrl/alt+left|right（tui.tree.foldOrUp / unfoldOrDown）须折叠或展开选中父节点的子会话行；上述键 须优先于 Editor 槽同名语义；面板关闭后键位恢复既有语义；搜索键入 须交给面板 filter 而非误提交 prompt。agent/bang busy 时 Enter 选定会话 不得 SwitchSession，须经通知条显示 atm10 约定文案（见 atc22），不得为此追加 ScrollNotice；idle 行为不变。
    场景: 续跑面板键
      当 以主机泵注入可恢复会话列表后提交 "/session-resume"
      那么 Resume 面板槽打开且经驱动列举可恢复会话

  @req:r1309
  规则: at-path-completion
    产品 Editor 须经包 CompletionSource 注册 AtPathSource，根目录默认为进程 cwd（harness MAY 注入测试根）；用户键入 @（及路径前缀）时 须弹出文件/目录补全；Tab/Enter 选定 须将路径引用写入 editor；Esc 关 popup 不得改已有非补全文本；提交消息时本变更 不得自动把文件内容读入 transcript（路径文本引用即可）。

    场景: 在路径弹出层与应用
      当 在编辑器键入 "@"
      那么 弹出路径补全且 Tab 写入路径引用
  @req:r1310
  规则: paste-collapse-submit
    产品 TUI 在 idle 提交、busy steer、busy follow-up、remember_editor_send（历史）以及 Ctrl+G 外部编辑器读出时，须使用 Editor::get_expanded_text（或 UiRoot 等价 API）作为发送/写入文本；显示层 须仍可经 get_text 展示 [paste #N …] 占位；不得把未展开的 paste marker 作为 prompt/steer/follow-up 交给 Driver。

    场景: 粘贴标记已展开时提交
      当 以主机泵在编辑器粘贴多段文本并提交
      那么 驱动收到的正文为展开全文
  @req:r1311
  规则: keybindings-catalog-hot-reload
    产品 TUI 须将已接线产品动作注册为 app.*（或文档约定的）keybinding id 并经 KeybindingsManager 匹配，不得在产品输入路径新增字面和弦硬编码；被收缩的动作 id（app-tui-mouse-actions default-binding-contraction）必须仍注册且分发可运行，但其默认和弦为空，仅用户重绑后生效；须在启动时从用户 agent 目录 keybindings.json（若存在）加载覆盖；须提供 reload_keybindings（或等价）在成功时替换当前会话绑定、失败时保留旧绑定并报告诊断；重载 不得清空 transcript 或 session 历史。

    场景: 键绑定重载失败保留旧
      当 以主机泵以损坏 JSON 请求重载键位
      那么 返回诊断错误且界面渲染正常
  @req:r1315
  规则: dollar-skill 补全与高亮
    产品 Editor 须经 CompletionSource 在键入 $ 时弹出已加载 skill 名补全；Tab/Enter 选定 须写入 $name；用户消息在 scrollback 中 须用 skill-ref 色高亮 $name token；不得另开 skill 色块或系统已加载行。

    场景: 美元符技能弹出层应用
      假如 已加载技能目录含 greet
      当 在编辑器键入 "$"
      那么 弹出技能补全且 Tab 写入 "$greet"
  @req:r1312
  规则: thinking-level-picker-only
    产品 TUI 不得注册全局 app.thinking.cycle，不得在 Editor 槽（非 Models）将 Shift+Tab 绑为 thinking cycle。thinking 档变更 须仅经 /model 槽（←→ / 槽内 Shift+Tab）或有参 /model <id>（可调默认声明列表末项，不可调为 off）路径提交。不得新增产品 /thinking-level slash；不得与 app.thinking.toggle（Ctrl+T 折叠）混淆；不得用包 ThinkingBorderLevel::cycle_next 作为产品真源。

    场景: 思考循环不已绑编辑器槽无头
      当 挂载空模型的编辑器交互面
      当 在编辑器槽按下和弦 "Shift+Tab"
      那么 编辑器文本保持为空且仍在编辑器槽
      当 在编辑器槽按下和弦 "Ctrl+T"
      那么 思考折叠默认态翻转且全帧不出现模型列表
  @req:r1313
  规则: paste-image-temp-path
    产品 TUI 须支持将系统剪贴板图片粘贴进对话：经 Driver 只读缝读取图片字节；成功时 须写入带不可预测名的 tempfile，并向 Editor 插入绝对路径纯文本（对齐 pi；不得要求 @ 前缀）；不得在 Editor 内嵌大段 base64；不得在 idle/busy 提交时把该路径转成 user AgentPart::Image；不得从 app/tui reach infra::clipboard 或 infra::image；当剪贴板无图（或读图失败）时 须经 Driver 尝试读取系统剪贴板 UTF-8 文本并插入 Editor；仅当图与文本皆不可用时 须向 scrollback 追加短 Error；不得 panic。

    场景: 粘贴图片暂存临时文件路径
      当 以主机泵注入剪贴板图片后按粘贴键
      那么 编辑器插入落盘路径文本且路径经 Driver 暂存
  @req:r1318
  规则: reload-soft-gate-keys
    产品 TUI 在 /reload 进行中（ath28）且无 overlay 时：须允许向 Editor 打字与 Ctrl+G 外编；Enter（普通上行、slash、bang）须硬拒绝并经通知条 body `reloading — wait`，不得调用 Driver::run / Command::Bash / 第二次 Reload，不得入 Command::Steer/FollowUp；Esc 与 Ctrl+C 须请求取消重载且 不得退出 TUI、不得打开会话树。有 overlay 时 Esc/Ctrl+C 须先关槽且 不得仅因此取消重载。取消或重载结束后键位恢复既有 idle/agent/bang 规则（ati2/ati10/ati19）。

    场景: 重载软门禁键无头
      当 以主机泵开启重载并输入草稿后按 Enter
      那么 通知条为 reloading 且草稿保留且未新增滚动提示
      当 经输入流注入 Esc 取消挂起重载
      那么 重载结束且通告为已取消
      当 重载结束后提交 bang 命令
      那么 键位恢复 idle 规则且 execute_bash 收到命令体
  @req:r1319
  规则: attach-queue-stats-calibrate
    产品 TUI attach 校准队列条深度时 须使用 Host 只读 queue_stats（或语义等价 unary）与下行 QueueUpdate；Remote 默认空深度 不得当作已清空。入队瞬间本地条文案 须保持可见，直到 Host 深度下降。

    场景: attach零深度保留本地条带
      当 以主机泵置零队列深度并注入 steer 后排空 pending
      那么 本地队列条文案不被空深度清除

  @req:r2988
  规则: queue-strip-hover-click
    产品 TUI 队列条非空时 须登记鼠标命中区：hover 须给弱可点强调（不洗底 / 不反色），左键点击 须将全部 steer / follow-up 文本还原进 editor（与 Alt+Up 同语义，含当前草稿拼接）、清空队列并聚焦 editor；空队列 不得登记命中区。activity-fold 多行折叠块 不得因此新增逐块 hover。

    场景: 队列条点击还原
      当 以主机泵忙碌插队后点击队列条
      那么 编辑器含排队文本且队列清空

  @req:r3088
  规则: keybinding-conflict-notice
    产品 TUI 启动与 `/reload` 后 须检查用户键位覆盖冲突，仅当冲突涉及至少一个用户覆盖时 以耐久滚动提示呈现（非通知条）：`Keybinding conflict: <key> → <id1> / <id2>`；多条合并，最多列 3 条；不得阻塞、退出或改键位；无冲突或仅默认冲突 不得提示。由 harness 覆盖，不扩 BDD step。

  @req:r3092
  规则: at-path-fd-completion
    产品 TUI `@` 路径补全 须优先用 fd（`fd` 或 `fdfind`）召回深层文件/目录，含 CJK 文件名；fd 不存在或结果为空 须静默回落现有单层 read_dir；`@` 空查询 须列顶层；目录项 须带 `/` 后缀；quoted 语义不变；不得新增配置或用户面开关。由引擎单测与 harness 覆盖。

  @req:r3357
  规则: help-panel-shortcut
    产品 TUI 在 editor 空且 help 面板关闭时，`?` 键 须打开快捷键面板且 不得写入 editor；editor 非空时 `?` 须按普通字符输入；help 面板打开时 `?` 或 Esc 须关闭面板；busy 时 Esc 须先关面板，不得 abort；help 面板打开时 Ctrl+C 须先关面板，不得清空输入或退出。面板内容 须由 keybindings 注册表动态生成；键位自定义后 须反映当前键位；面板只读，点击行 不得触发动作。由 harness 覆盖，不扩 BDD step。
