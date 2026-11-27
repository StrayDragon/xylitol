# language: zh-CN
# purpose: 鼠标优先交互：常用操作均有指针入口，键盘退为安全网与高级加速器；固定区动作 chip 与槽行点击语义。

功能: app-tui-mouse-actions

  @req:r3031
  规则: pointer-path-for-common-actions
    产品 TUI 的常用操作 必须均有指针入口：思维块展开、工具与 diff 块展开、输出视口展开、活动段展开与收纳、会话侧栏显隐与宽度档循环、队列取回、槽内列表选中与执行、槽关闭。键盘绑定 不得为这些操作的唯一入口。安全网动作例外：中断（Esc）、清空与退出（Ctrl+C）、提交（Enter）、外编（Ctrl+G）、图片粘贴（Ctrl+V）必须保留可用键位。

    场景: 所有常用操作均可经指针完成
      假如 产品 TUI 已就绪且存在可展开的思维块与工具块
      当 不按任何组合键而仅用左键与滚轮操作
      那么 思维块与工具块可展开可收纳且侧栏可开关
  @req:r3032
  规则: default-binding-contraction
    以下动作 id 必须保留注册与分发，但默认和弦必须为空：app.thinking.toggle、app.tools.expand、app.tools.blocks、app.activity.expandNearest、app.activity.collapseNearest、app.activity.displayLevel、app.session.sidebar、app.session.sidebarWidth。空默认和弦时这些动作 不得响应任何按键；用户经 keybindings.json 重绑后 必须恢复响应。绑定目录 不得因默认和弦为空而移除这些 id。

    场景: 收缩后默认和弦不触发动作
      假如 产品绑定目录使用默认配置
      当 依次按下 Ctrl+T 与 Ctrl+O 与 Alt+E 与 Alt+Shift+E 与 Alt+I 与 Alt+U 与 Alt+O 与 Alt+Shift+U
      那么 思维折叠默认态未变且工具块展开态未变且详情与侧栏未开关

    场景: 用户重绑后动作恢复响应
      假如 用户在 keybindings.json 将 app.session.sidebar 绑到 ctrl+b
      当 在编辑器槽按下 Ctrl+B
      那么 会话侧栏按既有开启路径上屏
  @req:r3033
  规则: dock-action-chips
    产品 TUI 末行右端、`╯` 上方 必须绘制 `◨` 输入标记，左键点击 必须走与 `app.session.sidebar` 相同的开启/关闭路径；命中 必须按屏上实际标记列，不得假设行尾（侧栏展开后行尾有侧栏内容）；侧栏开启时 `◨` 必须反色标识激活态；`◨` 未激活时 必须用 muted 默认色，不得随 thinking 强度变化；不得再绘制 `[侧栏]` chip。标准档（≥80 列）必须绘制 `◨`；窄于标准档 不得绘制 `◨` 或 `[侧栏]`（无入口），且下边框 保留 `╯`。下边框右端 必须绘制 `[步骤显示级别: <摘要|最近|完整|安静>]`，左键点击 必须原地循环显示等级并重绘 chip，不得推右上角通知；右键点击 必须重置折叠到 summary 初始态并给出右上角通知（成功 / 已是初始态）；不得绘制 `[重置折叠]`。`◨` 与 `[步骤显示级别: <级别>]` 必须与输入框边框同色：边框与角 必须取当前 thinking 档位对应色（经 ThinkingBorderLevel 派生），bash 强调色生效时同色跟随；不得写死 muted 或另立色值。chip 与边框同高：宽度不足时整 chip 不绘制，不得拆半或换行；不得因此增高编辑区。

    场景: 输入标记可点开侧栏
      假如 产品 TUI 就绪于 120 列终端
      当 左键单击下边框右端 ◨
      那么 右侧栏上屏且内容区让宽且 ◨ 反色

    场景: 窄终端不绘制输入标记
      假如 产品 TUI 就绪于 70 列终端
      当 渲染编辑区
      那么 无 ◨ 且无 [侧栏] chip 且无 [详情] chip

    场景大纲: dock 标记绘制判定
      假如 产品 TUI 就绪于 <终端宽度> 列终端
      当 渲染下边框右端
      那么 <绘制结果>

      例子:
        | 终端宽度 | 绘制结果 |
        | 120 | 绘制 ◨ 且左键点击走侧栏开关且绘制步骤显示级别 chip |
        | 70 | 不绘制 ◨ 与侧栏 chip 且下边框保留 ╯ |
  @req:r3034
  规则: dock-click-absolute-row
    固定区内的可点击元素 必须按终端绝对行命中，不得受 transcript 行数上限与视口滚动位置影响；同一屏幕格在滚动前后 必须命中同一动作。队列条 必须整条可点并走与 app.message.dequeue 相同的取回路径。未命中任何固定区元素的点击 不得被应用层吞掉。

    场景: 队列条点击取回排队文本
      假如 产品 TUI 忙碌且已排队一条 follow-up
      当 左键单击队列条
      那么 队列文本回到编辑器且队列清空
  @req:r3035
  规则: slot-row-click
    替换 editor 槽的列表面（会话树、resume、models、themes、MCP、场景）必须支持行点击：单击未选中行 必须只改变选中项且不执行动作；在已是当前选中行的同一行再点击 必须执行该行的主动作（与 Enter 同后果）。不采用双击计时。进行中或不可执行的槽态（resume 加载中）行点击 必须无操作。

    场景: 槽行首次点击只选中再次点击执行
      假如 打开会话树 槽且当前选中第一行
      当 左键单击第三行
      那么 选中项变为第三行且未发起 travel
      当 再左键单击第三行
      那么 发起一次 travel 且目标为第三行节点

    场景大纲: 槽行点击判定
      假如 列表面槽处于 <槽态>
      当 左键单击 <点击目标>
      那么 <行为>

      例子:
        | 槽态 | 点击目标 | 行为 |
        | 列表面就绪 | 未选中行 | 只改变选中项不执行 |
        | 列表面就绪 | 当前选中行 | 执行该行主动作且与 Enter 同后果 |
        | resume 加载中 | 任意行 | 无操作 |
  @req:r3036
  规则: slot-close-and-decision-chips
    每个替换 editor 槽的列表面 必须在其头行右端绘制可点击 [关闭] chip，点击走既有关槽路径；import 确认 必须绘制 [是] 与 [否] chip 并走既有决策路径；ask 问卷 必须绘制 [提交] 与 [跳过] chip 且选项行可点选，点击走既有选择与提交路径；capabilities 盘 行点击 必须直接切换该项开关（可逆，不经二次确认）。

    场景: 槽关闭 chip 回到编辑器
      假如 以斜杠命令打开模型选择器槽
      当 左键单击槽头 [关闭] chip
      那么 槽关闭且编辑器槽恢复且未提交模型变更

    场景: 能力盘行点击直接切换
      假如 打开能力覆盖盘
      当 左键单击某能力行
      那么 该能力开关翻转一次
  @req:r3037
  规则: echo-without-key-names
    产品 scrollback 与固定区的可点击提示 不得写组合键名称，必须以动作语义表达可点性：可展开块头 不得出现 () 包裹的 Ctrl+T / Alt+E 和弦；输出视口提示 必须为 click to expand / click to fold；队列条提示 必须为 click 语义（不得为 Alt+Up）；活动信封与簇头 不得拼接和弦旁注。折叠三角仍必须可见。中断回显 Running… 的 Esc 提示 必须保留。

    场景: 块头不写组合键
      假如 以场景构建器回放含思维块与工具块的序列
      当 渲染 scrollback
      那么 思维块与工具块头均不含括号组合键且含折叠三角

  @req:r3084
  规则: tool-args-chip-hit
    产品 TUI 工具块 `args` chip 须注册为折叠命中区，左键单击须切换该块参数折叠；命中区随帧绘制宽度与行高一致；chip 不得写组合键名。由 fold hit 与 harness 覆盖。

  @req:r3086
  规则: editor-chrome-chip-hit
    产品 TUI `[侧栏]` / `[重置折叠]` / `[步骤显示级别: <级别>]` chip 须按屏上实际绘制行注册命中；左键单击须分别切换侧栏、重置覆盖、原地循环 display level；宽度不足未绘制时 不得命中。由 harness 覆盖，不扩 BDD step。

  @req:r3286
  规则: slot-detail-scroll-pointer
    槽内详情视口 须 有指针入口：滚轮在视口内 须 滚动；gutter 顶部/底部 须 可左键点击跳转；命中 须 按屏上实际矩形；槽外点击 不得 被吞掉或穿透到 transcript 选区。

    场景: 详情视口滚轮滚动
      假如 `/mcp` 详情视口已渲染
      当 在视口内滚轮向下
      那么 滚动位置前进且不启动 transcript 拖选

    场景: gutter 顶部点击回顶
      假如 详情视口已向下滚动
      当 左键点击 gutter 顶行
      那么 滚动位置归零

  @req:r3336
  规则: pointer-capture-reclaim
    指针捕获闩 须 在丢失 Up 后仍可回收：新 Down 距闩建立超过阈值 须 先回收再按未捕获处理；相位改写 须 清 pending_click；Up 须 清 down_cell 与 dragged。由单测覆盖。

    @transitions
    场景大纲: 指针捕获闩推进
      假如 指针捕获处于 <from> 且守卫为 <guard>
      当 发生 <event>
      那么 进入 <to>

      例子:
        | from     | event          | to       | guard                    |
        | 未捕获   | 按下捕获区     | 已捕获   | 命中捕获区               |
        | 未捕获   | 按下捕获区     | 已捕获   | 浮层捕获                 |
        | 已捕获   | 抬起           | 未捕获   | Up 清 down_cell 与 dragged |
        | 已捕获   | 拖动           | 已捕获   | 消费指针且不触发选区     |
        | 已捕获   | 丢失 Up 后新按下 | 未捕获 | 距闩建立超过阈值         |
        | 已捕获   | 新按下未超阈值 | 已捕获   | 按已捕获处理             |
        | 未捕获   | 相位改写       | 未捕获   | 清 pending_click         |

  @req:r3337
  规则: gutter-drag-reset
    gutter 拖拽 须 在新 Down 与指针移出 gutter 列时复位 grab；不得 因丢失 Up 残留拖拽态。由单测覆盖。

    @transitions
    场景大纲: gutter 拖拽推进
      假如 gutter 拖拽处于 <from> 且守卫为 <guard>
      当 发生 <event>
      那么 进入 <to>

      例子:
        | from   | event          | to       | guard                    |
        | 未抓取 | 在轨道按下     | 已抓取   | 命中轨道列且非边框行     |
        | 未抓取 | 轨道外按下     | 未抓取   | 不在轨道列               |
        | 已抓取 | 拖动仍在轨道   | 已抓取   | 按 grab 偏移滚动         |
        | 已抓取 | 拖动移出轨道   | 未抓取   | 指针移出 gutter 列       |
        | 已抓取 | 抬起           | 未抓取   | Up 清 grab               |
        | 已抓取 | 丢失 Up 后新按下 | 未抓取 | 新 Down 无条件复位       |
