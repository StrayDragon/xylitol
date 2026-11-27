# language: zh-CN
# purpose: 固定区承载主题词元、字形、状态槽、页脚、通知栈与待办栏的非滚动布局行为。
@flow
功能: app-tui-fixed-zone

  @req:r1214
  规则: idle-status-omitted
    产品 UiRoot 空闲时 status 槽 须保留 1 行空白；忙碌时 须至多独立 1 行短状态；不得将 Working 等忙碌文案并入 footer。

    场景: 空闲状态保留空白行
      当 以空闲与忙碌两种 UiModel 渲染固定区
      那么 空闲帧不含忙碌短词且忙碌帧恰一行 Working 且 footer 不含 Working
  @req:r1224
  规则: footer-minimal
    产品 footer 须为 1 行 dim 文本，显示 active（in-flight 或当前 turn 已绑定）的 model，而非仅裸读 selected；字段序为 cwd · model · thinking 标签（形如 `cwd · model · thinking off` 或 `· xhigh`，level 文案为该档位的显示名，off 时用 `thinking off`；字段间只用 ` · `，不得在 thinking 前再加装饰 `•`）；当 active 模型无思考或仅不可调 off 时 须省略 thinking 段；并在可获得 ContextTokenEstimate 时追加 `· used … tokens`（文案按 TokenProvenance：Api 为 used C tokens，Heuristic 为 used ~C tokens，Unknown 为 used ? tokens；其中 C 为与 window 同源的紧凑计数，见 atc24）；当当前模型 context_window > 0 时 须在 used 字段后追加派生占用比（见 atc21）；并在可获得 prompt cache 读取状态时 须在 used 字段后、占用比之前追加 `· cache N`（命中 N tokens）或 `· cache ?`（上游未上报）；不适用或缺省时 须省略，不得伪造 `cache 0`；不得在 footer 展示队列计数徽章（如 `q:sN|fM`；队列可见性见 ati11 / atc26）；无估计数据时 不得伪造 used 0；不得常驻快捷键墙；放不下时 须截断右侧而非增高。编辑区上边框右端 可以承载阶段名；下边框右端 承载 `[步骤显示级别: <级别>]`；末行右端 承载 `◨`；不得再画 `[侧栏]`、`[重置折叠]`、`[详情]` chip；chip 与边框同高，不得使 footer 或编辑区增高、不得换行，宽度不足时整 chip 不画。

    场景: 页脚单一行带启发式来源
      当 以 Heuristic 上下文估计驱动 footer token 字段
      那么 footer 为单行且含 used ~C tokens 波浪号且无队列徽章

    场景: 页脚缓存三态
      当 以缓存命中上下文估计驱动 footer token 字段
      那么 footer 含 used C tokens 与 cache N 且 cache 段在占用比之前
      当 以上游未上报缓存上下文估计驱动 footer token 字段
      那么 footer 含 cache ? 且不得伪造 cache 0
      当 以不适用缓存上下文估计驱动 footer token 字段
      那么 footer 不含 cache 段
  @req:r1233
  规则: theme-glyphs-config
    产品 host 须经 Palette::dark()（或等价闭包）将语义色注入组件主题；glyph 档（unicode/ascii）须由显式配置切换，不得做运行时字体探测；产品 MVP 不得默认开启 theme auto。
    场景: 字形设置按配置不字体探针
      假如 折叠字形环境未指定（默认 Unicode 集）
      当 读取折叠与展开字形
      那么 折叠为 ▸ 展开为 ▾ 且各占单列
      并且 切换环境变量 XYLITOL_TUI_GLYPH_SET=ascii 并重新读取
      并且 折叠回退为 > 展开回退为 v 且各占单列

    场景: 语义颜色来自单一词元来源
      当 读取 token 检查脚本与色板
      那么 单一脚本对照 DESIGN 与 Palette
  @req:r1234
  规则: design-docs-ssot
    产品 TUI 视觉须以 DESIGN.md frontmatter 为书面色板 SSOT，Palette 为运行时快照；组件行为以产品代码与面 AGENTS 为准。不得另立平行设计稿目录作为运行时真值。

    场景: 词元校验为门禁
      当 读取 token 闸接线
      那么 token 闸由 qa-check-tui-tokens 执行

    场景: 表面agent指向至已写文档
      当 读取 tui 面 AGENTS 摘要
      那么 摘要写明先读产品代码与 DESIGN.md
      并且 摘要写明改色板须跑 token 闸
  @req:r1235
  规则: demo-theme-auto-detect
    agent_demo 须默认使用 Dark token 集；当启用主题自动探测（环境变量或 harness API）时 须经 package terminal_colors 纯函数切换 Light/Dark，并在 layout 壳（footer 或系统行）暴露当前 theme_mode；不得将自动切换设为产品 MVP 默认。

    场景: 演示缺省暗色带显式自动
      当 读取 demo 主题探测接线
      那么 缺省为 dark 且自动切换需显式开启
  @req:r1236
  规则: idle-editor-compact
    产品空闲且 Editor 草稿为空时操作区可见内容行 须紧凑（对齐 agent_demo 观感：上下 ─ 保留，避免大块空盒）；有多行草稿时 须仍可按既有 terminal_rows/max_vis 规则长高。

    场景: 空闲编辑器区保留压缩边框
      当 以空闲 UiModel 渲染固定区
      那么 编辑器操作区保留上下横线边框且无大块空盒
  @req:r1237
  规则: busy-status-spinner
    产品 agent-busy status 行 须为至多一行：左侧 lead 为 accent spinner（或等价动画帧）加短词（须作为同一组合贴左，不得用 space-between 拆开 spinner 与短词）；idle 须仍保留 1 行空白；不得把 spinner 画进 footer。

    场景: 忙碌旋转标单一行
      当 以忙碌 UiModel 渲染固定区
      那么 恰一行含 spinner 短词且 footer 不含该短词
  @req:r1238
  规则: user-message-no-wash
    产品 scrollback 用户消息行默认 不得应用 DESIGN user-message-bg 全行淡底；须保留消息文本语义前缀（如 ❯ / glyph）；不得为用户行画 status 轨。

    场景: 用户消息保留前缀无清洗
      当 以含用户消息的 UiModel 渲染 scrollback
      那么 用户行保留语义前缀与正文
  @req:r1239
  规则: compaction-retry-single-status-line
    产品 TUI 在 Compacting 或 Retry n/m 忙碌态时 status 槽 须仍至多独立 1 行（spinner+短词）；压缩/重试细节 须走 scrollback 滚动提示（ScrollNotice）而非增高 status；不得常驻多行 compaction/retry layout 条。

    场景: 压缩中状态保持单一行
      当 以 Compacting 忙碌态 UiModel 渲染固定区
      那么 恰一行 Compacting 且 footer 不含 Compacting
  @req:r1215
  规则: abort-status-idle
    产品在用户 abort 后 status 槽 须回到 0 行（idle）；取消说明 须走 scrollback 滚动提示一行而非增高 status；bang 执行中 MAY 使用单行 Running。

    场景: 中止返回状态至空闲
      当 以主机泵开启忙碌流并按下 Esc 后收流关闭并渲染
      那么 帧内不再含忙碌短词且滚动提示含取消说明一行
  @req:r1216
  规则: models-picker-footer
    经 models 槽或 /model <id> 成功更新 selected 后：idle 时 footer model/thinking 须反映新 active（与 selected 收敛）；agent-busy 时 footer 须立即反映当前 selected（turn 绑定语义：本轮生成仍用开跑时绑定，由 Host 保证）；产品面 不得渲染换模预告（Next turn cue 已随 attach run 绑定退役）。无思考模型 须省略 footer thinking 段。

    场景: 模型选择器页脚反映活动
      当 以主机泵在 idle 提交 "/model fake"
      并且 渲染当前主机帧
      那么 footer 反映新 active 模型且无换模预告
  @req:r1217
  规则: status-spacer-above-editor
    产品 TUI status 槽 须恒为 1 行：busy 时渲染一行 spinner 短词，idle 时保留一行空白呼吸间距（不得显示 Ready 文案）；不得保留额外前导空行或 0 行；对齐 agent_demo status_lines 与 status.md。

    场景: 空闲无就绪措辞
      当 以空闲 UiModel 渲染固定区
      那么 帧内不出现 Ready 文案
  @req:r1219
  规则: footer-token-refresh
    产品 host 须在 session tree travel 换叶、CompactionEnd、turn 收尾 settlement（经 StepEnd 携带或独立 ContextTokenSettlement 事件或 Driver 缓存）、以及 turn 进行中有可用 Api usage 更新时（节流）刷新 footer token 字段；刷新 须经 settlement snapshot 或 Driver 只读 estimate_context_tokens（或等价 seam）且异步不阻塞输入；同一 turn 在已应用 TurnSettled settlement 后，stream close / AgentEnd 不得再触发第二次 estimate；不得在每个 TextDelta 上全量重算上下文估计。

    场景: 页脚词元刷新单一估算
      当 以固定估计驱动一次 footer token 刷新
      那么 驱动估计恰被调用一次
  @req:r1220
  规则: 主题热应用
    产品 TUI 须能按主题名（至少内建 dark/light）将 Palette 应用到 LayoutTheme/UiRoot；未知或非法名 须保留旧主题并报告诊断；重载 不得清空 transcript。

    场景: 未知主题保留旧与诊断
      当 以主机泵在 idle 提交 "/theme no-such-theme"
      那么 报告诊断且界面仍正常渲染
  @req:r1221
  规则: theme-slash-slot
    产品 /theme 无参 须使用独立 editor 槽（Themes SelectList，对齐 Models 槽模式）挂载内建主题项；选中 须调用已有主题热应用路径（atc15）并关闭槽；Esc 须关闭槽且 不得改主题；不得解冻 Plate/Settings/Choice 活板；不得将 theme auto 或 demo Ctrl+P theme-toggle 设为产品默认。

    场景: 主题槽Esc关闭无变更
      当 以主机泵在 idle 提交 "/theme"
      那么 主题列表槽打开
      当 关闭当前槽
      那么 槽回到编辑器且未报错
  @req:r1222
  规则: thinking-border-and-footer
    产品 TUI 须将当前 Driver thinking level 映射为 ThinkingBorderLevel 并经 apply_thinking_border（或等价）染色 Editor 操作区边框；footer 须同步显示对应 level 标签（见 atc2）；主题切换后 须按新 Palette 重涂 thinking 边框；bash 强调色边框（ati15）开启时 须覆盖 thinking 边框，退出 bash 前缀后 须恢复当前 thinking 边框而非仅 muted。

    场景: 思考档位显示于页脚
      当 以布局根设置 thinking 档 "high" 后渲染
      那么 footer 含该档位标签
  @req:r1223
  规则: loaded-resources-slot
    产品 UiRoot 须在 scrollback 上方渲染 loaded-resources 槽：Codex 风边框卡片（>_ XYlitol + model/directory；有 skills 时 skill-ref 色 skills 行并换行全量；有 MCP 时 success 色 mcp 行）；MCP 连接进行中时 mcp 行 须显示可区分的 connecting 进度（含已配置数或 i/n 与当前 server id 或等价），完成后 须收敛为 connected 摘要（已连接 id 与工具数或等价）。Host 侧已有成功连接时 不得把头卡停在仅 `N configured · 0 connected` 且无 connecting 进度、无失败诊断。bootstrap 未完成且新 snapshot 无 MCP 时，不得把上一份有 MCP 的 mcp 行隐藏；bootstrap 完成且确认无 MCP 后才可隐藏。失败诊断 须可感且 不得用逐步滚动提示刷墙。不得展示木糖醇中文标签；不得渲染 ASCII logo 艺术字；不得用省略号截断资源名；不得列出或暗示存在 prompt templates（产品无此能力）；不得展示密钥或完整 env。snapshot 携带 obs_diag（观测通道短诊断）时卡 须追加一行 obs 诊断（与 mcp 失败诊断同形：单短行、无密钥、无完整 env）；absent 时 不得占行。

    场景: 已加载资源卡片渲染技能与MCP
      当 以含 skills 与 connecting MCP 的资源快照渲染头部卡
      那么 卡含 skills 行与 mcp 行且展示连接进度

    场景: 头部卡含产品名
      当 以含 skills 与 connecting MCP 的资源快照渲染头部卡
      那么 卡含 XYlitol 且不含木糖醇
  @req:r1226
  规则: footer-derived-context-percent
    当 footer 已展示 ContextTokenEstimate 且当前模型 context_window > 0 时，须在 used 字段后追加派生占用比：percent = tokens/context_window*100（展示 1 位小数）与紧凑 window（如 128k），形如 ` · 32.8%/128k`（used 侧紧凑例：`used 42k tokens · 32.8%/128k`）；Heuristic 须为 ` · ~p%/W`；Unknown 且有窗 须为 ` · ?%/W`；context_window 为 0 或不展示 used 字段时 不得追加 %；该百分比 须仅作展示，不得作为 should_compact / reserve 触发 SSOT，不得恢复 compaction_threshold 或百分比闸配置。

    场景: 页脚派生百分比来自API用量
      当 以 Api 来源 42k tokens 与 128k 窗口驱动 footer
      那么 footer 含 used 42k tokens 与 32.8%/128k 派生占用比
  @req:r1227
  规则: toast-notice-ephemeral
    产品 TUI 须提供通知条（toast notice）：固定于固定区、位于 status/spinner 槽上方恰好一行；前景 须用 warning token（非 muted、非 accent）；可见文案 须以字面前缀 `Error: ` 开头后接 body；不得写入 UiModel.entries / UiEntry；新通知 须替换旧通知（单槽）；显示后 须在约定 TTL（默认约 3–5s）内经 idle_tick/step 自动清除。通知条 仅用于**需要用户立刻处理的阻塞拒绝、软闸或即时失败**（如 reload 等待、busy 会话切换拒绝、链路 down/recovered）；不得承载耐久结果、导航完成、估算来源说明或对话正文/下轮预告。agent/bang busy 下 Resume 面板 switch/rename/delete 拒闸（见 atm10）须走通知条，不得再追加 UiEntry::ScrollNotice。

    场景: 提示条单一槽替换带错误前缀
      当 连续推送两条通知条后渲染
      那么 仅见后一条且以 Error: 前缀且未写入对话条目
  @req:r1930
  规则: client-notice-stack
    产品 TUI 须在视口右上角提供客户端通知栈：纵向堆叠、最新在上、同时最多约 3 条，TTL 到期自动消失；成功确认（至少复制成功 Copied、Copied Last Msg）以 ✓ 起头。该右上角 须为当前已裁切的可见 transcript 视口，滚动对话后 须仍钉在该角；不得写在滚动内容缓冲第 0 行并随内容滚出视口。不得写入对话条目 / ScrollNotice；不得计入下缘 Fixed-Zone Footprint；不得使用通知条的 Error: 前缀。不得把导航瞬时（switched →、forked →、cloned →、imported →、restored →、new session →、history @）放入本栈（那些走滚动提示尾插，见 r1953 / r1330）。不得把估算来源说明、模式说明或耐久结果放入本栈；Heuristic 仅由 footer 的 `~` 表达。Print 面 不得展示该栈。本波 不得要求栈内键盘动作或展开侧板。
    场景: 提示栈已复制不错误栏
      当 臂装复制成功提示后渲染主机帧
      那么 右上角通知栈含 Copied 且不以 Error 前缀冒充
    场景: 提示栈已复制钉住已滚动视口
      假如 对话内容高于可见 transcript 窗且视口未停在内容顶
      当 臂装复制成功提示后渲染已裁切视口
      那么 可见视口顶部含 Copied 且不以 Error 前缀冒充
  @req:r2958
  规则: notice-taxonomy
    产品 TUI 的通知面 须按单一分类选择：**通知条**只承载需要立刻处理的阻塞拒绝、软闸或即时失败；**右上角通知栈**只承载即时确认（复制成功）与短时客户端提示；**滚动提示**承载耐久导航结果、操作结果与错误（rename/delete/import/export/fork、model/thinking 失败、compaction/retry 细节）；**系统消息**承载必须进入模型上下文的耐久信息。耐久结果 不得只以通知条呈现；瞬时闸门 不得制造滚动噪声；估算来源 不得另立通知面（footer `~`/`?%` 已表达）。分类 须以调用点审计与单测锁定。goal 续跑指导（user 角色、`<system-reminder>` 整包）与 context_reminder 注入行 须归入**系统消息**面：须进 scrollback 滚动区，呈现 须剥标签并 muted 绘制，不得伪装为真人输入，也不得只走通知条或通知栈。

    场景: 通知面按分类选择
      假如 发生阻塞拒绝、复制成功或导航结果
      当 选择通知面
      那么 分别进入通知条、通知栈或滚动提示

  @req:r1228
  规则: fixed-zone-footprint-term-budget
    产品 TUI 须维护 Fixed-Zone Footprint（单表或单函数 SSOT）：按终端行高 term_rows 为下缘固定区预留最小行（status 恒 1 行、footer 1 行、hint 行恒按 1 行计入；非空 queue strip / 通知条 / 待办栏各按其实际行计入；右上角通知栈 不得计入该下缘预留）。EditorSlot 内带 max_visible 的列表/树（至少 Resume、Tree、Models、MCP、Themes、Import）body 可见行顶 须 = term_rows 减去上述 reserved 与槽头行后的预算且 须 ≥ 1；不得以与 term_rows 脱节的硬编码 10 作为运行时顶。content-end 视口下，短终端 agent-busy 且上述高槽打开时，视口内 须仍能看到 status lead（Working 或等价 spinner 短词）。不得为本需求改 xylitol-tui content-end 视口语义或引入引擎级 bottom-fixed-zone pin（除非另开变更）。

    场景: 短终端忙碌状态可见
      当 以小高度终端渲染忙碌帧
      那么 status lead 短词在视口内可见
  @req:r1229
  规则: footer-used-compact-count
    footer used 字段中的可数 token 计数 C（atc2/atc13）须与 context_window 紧凑展示使用同一算法（实现单点，勿另立第二套阈值）：C<1000 须为十进制全量；1000≤C<10000 须为一位小数的 k（如 1.0k）；10000≤C<1000000 须为四舍五入整 k（如 42k）；更大 须用 M 同理。Unknown 的 `?` 不得套用紧凑。不得去掉 tokens 词。

    场景: 页脚使用压缩K记法
      当 以 42000 与 8123456 两种 token 数驱动 footer
      那么 分别展示 used 42k tokens 与 used 8.1M tokens 且保留 tokens 词
  @req:r1230
  规则: reload-status-and-toasts
    产品 TUI 在 /reload 进行中（ath28 reload 态）时 status 槽 须显示 Loader 形态：一行 spinner+短词 `Reloading`（lead 贴左，与 atc7/atc12 同形）；不得冒充 agent Working 或 Assembling；该态下 status 右侧 不得显示 mcp pending cue 或任何换模预告。软闸拒提交、取消收口、失败收口的通知条 须走 atc22：body 分别为 `reloading — wait`、`reload cancelled`、`reload failed — see report`（可见前缀 `Error: `）；取消与失败 须另有滚动提示报告（见 ath28），软闸拒提交 不得为此追加 ScrollNotice。reload 结束后 status 须回到 idle 1 行空白（保留呼吸空行）。

    场景: 重载状态单行重载中
      当 以主机泵进入 reload 进行中态后渲染
      那么 status 显示 Reloading 短词且不冒充 Working
  @req:r1231
  规则: fixed-zone-no-extra-undocumented
    产品 TUI 固定区（footer / status / 队列条 / 通知条 / 待办栏等）可观察文案与徽章 须仅来自文档化视觉 SSOT（见 atc4）已声明的槽与字段；不得另加 SSOT 未声明或已废弃的冗余展示（避免用户疑惑）；队列可见性 SSOT 为中间队列条（逐条队列行，行首 muted 组标签 `Steering` / `Follow-up`，见 ati11），不得再在 footer/status 重复队列计数徽章。

    场景: 固定区槽顺序
      当 产品 TUI 同时存在非空待办栏、队列条与通知条
      那么 从上到下 为队列条、待办栏、通知条、status、editor

    场景: 页脚携带无队列徽标
      当 以 Heuristic 上下文估计驱动 footer token 字段
      那么 footer 为单行且含 used ~C tokens 波浪号且无队列徽章
  @req:r1232
  规则: tool-header-timeout-note
    命令类工具（bash/grep/find）的模型显式 timeout 请求 须在工具行 header 的按键提示 (Alt+E) 前以 muted 文本显示 (timeout {N}s)（N 为钳制后的生效秒数）；省略（走工具默认）时 不得显示。注记为静态文本，不得做倒计时或运行中改写。

    场景: 工具头超时注释显示当已请求
      当 以带与不带 timeout 的工具条目渲染 scrollback
      那么 带 30s 的显示 (timeout 30s) 且省略的不显示 timeout 注记
  @req:r21
  规则: todo-bar-dock-member
    产品 TUI 待办栏 须为下缘固定区成员：有 Todo 条目时驻留于队列条与通知条之间，通知条仍紧贴 status、status 仍紧贴 editor；空表 须占 0 行。待办栏 不得写入对话条目，不得冒充 status、footer、通知条或队列条。收起摘要行、展开后的条目行、换行续行与摘要行上方的一行空白分隔 须计入 Fixed-Zone Footprint 实际行（可见行，不含未滚入内容）；待办栏 不得画上下轮廓，也不得在边框写 `↑ N more` / `↓ N more`。

    场景: 待办栏位于介于队列与提示条
      当 产品 TUI 同时存在非空待办栏、队列条与通知条
      那么 从上到下 为队列条、待办栏、通知条、status、editor
      并且 空表时待办栏 占 0 行

  @req:r2904
  规则: 会话侧栏
    产品 TUI 须提供会话侧栏，仅占 transcript 区，不得覆盖输入框与下缘固定区（队列条 / 待办栏 / 通知条 / status / tray / editor / footer）；下缘固定区 须保持全宽。除 `app.session.sidebar`（默认无和弦）外 须有屏上入口——下边框最右端 `◨` 可左键点击显隐；不得再画 `[侧栏]` chip；窄档 `◨` 隐藏时 不得渲染侧栏入口。DockRight 可用时 须按全宽减侧栏宽重排 transcript（换行按内容宽，不得以覆盖截断冒充让宽），侧栏 须在 transcript 区内绘制，不得整高。侧栏宽度 须支持任意值（preferred + min/max），24/32/40 为快捷档；拖拽 separator 须在 min/max 内调整宽度；DockRight 须保证内容区至少 40 列。侧栏高度 须支持可见高度上限 + 内部滚动：min 3 行，max 须为 `min(60% × transcript_rows, 24)` 行；内容不足 须按实际高度收口；内容超出 须可滚动。窄 / 矮时 须先降级为 `FloatRight` 悬浮侧栏（不重排 transcript，clip 到 transcript 矩形），仍不足 则隐藏；切换动作 须静默。降级 / 隐藏 须保留“想开”状态；空间恢复 须自动回到 DockRight。侧栏开启时滚动槽（gutter）须贴内容右边界（侧栏左缘），侧栏带内 不得渲染滚动条；鼠标滚轮与选区 须以侧栏实际矩形为界：侧栏带内滚轮 只作用于侧栏自身内容；点击侧栏带 须收起侧栏；侧栏命中区 须捕获指针，选区不得穿透。固定区命中 须按终端绝对行，不受侧栏影响。侧栏 须仅标准档及以上（≥80 列）以 DockRight 可用；FloatRight 须在 `term_cols >= 26` 且 `transcript_rows >= 3` 时可用；否则隐藏。宿主让宽对账 须与侧栏布局同口径推导——DockRight 才让宽，FloatRight / 隐藏不让宽。顶部 loaded-resources 卡片 不单独避让。宽度 / 高度上限 须经 client-local 存储全局持久化。

    场景: 会话侧栏切换与恢复
      假如 产品 TUI 主循环就绪
      当 左键单击下边框右端 ◨
      那么 右侧栏上屏且内容区让宽
      当 再次左键单击该标记
      那么 侧栏消失且内容区恢复

    场景: 侧栏宽度档循环
      假如 产品 TUI 主循环就绪且侧栏已开启
      当 循环侧栏宽度
      那么 侧栏宽度按 24/32/40 档变化且内容区不少于 40 列

    场景: 点击侧栏带关闭且选区不穿透
      假如 侧栏已开启
      当 点击侧栏带
      那么 侧栏关闭且内容区无选区

    场景: 侧栏带内滚轮不滚动内容区
      假如 侧栏已开启且内容区已滚动
      当 在侧栏带内滚轮
      那么 内容区滚动位置不变

  @req:r2936
  规则: 历史窗口与加载更早
    产品 TUI 会话滚动区 须按窗口加载历史：首屏取最新一页，向上滚动到顶时逐页向前加载更早条目；单页 200 条、端侧窗口上限 800 条。窗口超限时 最旧一页 须回落为顶部居中可点击提示行；提示行 须区分两种状态：盘上仍有更早条目时 表达「加载更早」（形如 `↑ 加载更早的 200 条（还有更早内容）`），仅窗口溢出且盘上已无更早条目时 表达「更早内容已收起（点击展开）」，不得复用「加载更早」文案。点击「加载更早」须前置加载更早一页；点击「已收起」须从端侧已加载缓冲恢复被裁页；两者 均须保持滚动锚点不跳。端侧已加载缓冲 须有上限（`HISTORY_WINDOW + HISTORY_PAGE`）：初始化或合并超限时 须淘汰最旧条目，并把「盘上仍有更早条目」置为真；提示行 须随缓冲真实状态回落为「加载更早」，不得在缓冲已淘汰时仍冒充「已收起」。缓冲淘汰后 点击「加载更早」须以最早已保留条目为锚点回源。盘上无更早条目且无窗口溢出时 不得渲染提示行，短会话 不得出现任何分页提示。该提示行 须计入滚动区内容行，不得占用固定区槽位，也不得冒充通知条或待办栏。

    场景: 首屏只加载最新一页
      假如 会话条目数超过单页上限且产品 TUI 打开该会话
      当 渲染滚动区
      那么 仅展示最新一页且顶部提示行标记尚有更早条目

    场景: 滚顶加载更早
      假如 滚动区已停在顶部且尚有更早条目
      当 触发加载更早
      那么 前置加载更早一页且视口锚点保持在原条目

    场景: 窗口溢出后提示为收起而非加载更早
      假如 会话条目数超过端侧窗口上限且盘上已无更早条目
      当 渲染滚动区
      那么 最旧一页收起为提示行且文案表达更早内容已收起

    场景: 缓冲超限后回退为加载更早
      假如 已加载缓冲超过端侧缓冲上限
      当 合并更早一页
      那么 缓冲不超过上限且提示回退为加载更早

    场景: 短会话无分页提示
      假如 会话条目数不足单页上限
      当 渲染滚动区
      那么 不出现任何加载更早提示


  @req:r2986
  规则: secondary-text-contrast
    产品默认暗色主题的次要文本 `muted` 在 `surface` 上的对比度 须 ≥ 4.3:1；`tool` 与 `diff-context` 须保持不高于 `muted` 的层级，不得为提对比度而把工具摘要提到与 status/footer 同级。对比度按 WCAG 相对亮度公式计算。

    场景: 默认暗色次要文本对比度达标
      当 读取产品默认暗色次要文本与表面色
      那么 muted 对比度不低于 4.3 且 tool 不高于 muted

  @req:r3080
  规则: stage-name-display
    产品 TUI 编辑区上边框右端 须显示当前会话阶段名（muted，右对齐）；阶段名超宽 须以 `…` 截断，不得换行或使编辑区增高；无阶段名时 不得留空槽或伪造占位。阶段名 须复用 session display name，不得新建平行标题存储；fork 后 须显示继承的父名。由 harness 与 snapshot 覆盖，不扩 BDD step。

  @req:r3085
  规则: editor-chrome
    产品 TUI 编辑区上/下边框 须用圆角 `╭╮╰╯`，角与边框 须同色并跟随输入框 thinking/bash 色；阶段名 右对齐上边框；下边框右端 须有 `[步骤显示级别: <级别>]`；不得显示 `[侧栏]`、`[重置折叠]`、`[详情]` chip 或会话详情覆盖弹出框；内容行 须有左右 `│` 竖边，末行左侧 须绘制用户 glyph（默认 `❯`，ASCII `>`）；`◨` 须固定在末行右端、`╯` 上方，下边框 须保留 `╯`，命中按屏上实际列（含侧栏展开后），左键切换侧栏；窄档 <80 列 隐藏 `◨` 且末行右端 须为 `│`；`❯` 须使用 user 色；`[步骤显示级别: <级别>]` 与未激活 `◨` 须使用 muted 默认色；按钮 不得随 thinking 强度变化；边框与角 仍须跟随 thinking/bash 色；内容行 不得重建或剥离 ANSI，光标样式 须保留；边框内部截断 不得显示省略号；多行输入溢出时 须保留编辑器 `↑/↓ N more` 提示，再拼阶段名/摘要 chip，不得覆盖提示或断边框；状态 spinner 须固定 `⬢` 字形，以 1.2s 正弦在 accent 亮/暗间平滑脉冲（100ms tick），不得换字形或每帧翻转；固定区高度 不得因 chip 或标题变化。由 snapshot 与 harness 覆盖，不扩 BDD step。

  @req:r3284
  规则: slot-bounded-detail-viewport
    替换 editor 的槽内详情内容（至少 `/mcp` 诊断详情）须 在固定高度视口内显示：内容按内容宽换行，超出视口高度时 可滚动；详情视口高度 须 计入 Fixed-Zone Footprint，列表 body 预算 须 相应扣减；短终端 须 仍保留 status 与 editor；不得 以撑高槽或仅 `…` 截断代替。
    详情视口 须 支持 PageUp/PageDown、滚轮与 gutter 顶部/底部点击。

    场景: 窄宽 mcp 详情可滚动且不挤压 status
      假如 终端宽 100 列高 30 行且 `/mcp` 含超过 4 行的诊断详情
      当 渲染槽
      那么 详情视口高度不超过 4 行且 status 与 editor 可见且详情可 PageDown 滚动

    场景: 短终端不溢出
      假如 终端高 16 行且 `/mcp` 槽打开
      当 渲染槽
      那么 槽总行数不超过 term_rows 且 status lead 可见

  @req:r3356
  规则: footer-hint-line
    产品 TUI 须在 footer 下方渲染第二行 hint 占位行，行数恒为 1（不得随 editor 内容出现/消失引起固定区高度变化）：editor 空且 help 面板关闭时 须显示 `? shortcuts`；editor 非空时该行 须 为空白占位（不显示任何文案）；help 面板打开 须显示 `? / Esc close`。hint 可见文案 须为 dim 文本，`?` 可以用 accent；不得写入对话条目或会话历史；不得常驻快捷键墙。hint 行 须计入 Fixed-Zone Footprint。由 harness 与 snapshot 覆盖，不扩 BDD step。

  @req:r3369
  规则: 帮助框停靠固定区顶
    快捷键帮助面板打开时 须渲染在下缘固定区最上方（滚动区之下、队列条之上）；面板开合 仅 由滚动区高度让位承担，status / tray / editor / footer / hint 行的屏上绝对行位 不得 因面板开合位移。由 harness 帧断言覆盖，不扩 BDD step。

  场景大纲: 固定区停靠推进
    假如 固定区处于 <from>，面板类型为 <panel>
    当 执行 <event>
    那么 固定区进入 <to>

    例子:
      | from     | panel  | event        | to          |
      | 未展开   | 帮助框 | 打开帮助     | 已展开      |
      | 已展开   | 帮助框 | 关闭帮助     | 未展开      |
      | 未展开   | 通知栈 | 推入通知     | 已展开      |
      | 已展开   | 通知栈 | 通知到期     | 未展开      |
      | 未展开   | 队列条 | 推入排队项   | 已展开      |
      | 已展开   | 队列条 | 取回排队项   | 未展开      |
      | 未展开   | 待办栏 | 出现待办     | 已展开      |
      | 已展开   | 待办栏 | 待办清空     | 未展开      |
      | 已展开   | 通知栈 | 关闭全部通知 | 未展开      |
      | 已展开   | 队列条 | 清空队列     | 未展开      |
