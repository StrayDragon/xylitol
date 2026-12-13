# language: zh-CN
# purpose: 观测管线在组合根一次性装配 fastrace 时间线与文件日志，且只写文件不写标准输出；可选 OpenTelemetry OTLP/HTTP 出口在 opt-in 出口之上叠加 Langfuse 会话、GenAI 属性、xylitol.obs.lane 与 轮次内父子 span 树。
功能: infra-observability

  @req:r1461
  规则: 调试观测管线
    应用 须在组合根恰好一次装配观测后端：级别 log 与本地 fastrace FileReporter 须只写入 agent 日志目录下的文件（如 xylitol.log / provider-trace.jsonl），须不写 stdout 或 stderr，以免破坏 TUI Inline viewport 与 DSR。禁止使用会打印到 stderr 的 ConsoleReporter。本地 file 激活 须仅由环境与构建配置驱动（无 CLI flag）：debug 构建（cfg(debug_assertions)）须默认启用；release 须默认关闭，经 XYLITOL_DEBUG / RUST_LOG（级别日志）与 XYLITOL_PROVIDER_TRACE（provider timeline）显式打开。可选远程 OTLP 出口 可由 AppConfig.[otel] 控制且默认关闭（见本文件 otel远程出口显式启用），不得与本地 file 闸混为一谈。文件写入 须同步 append（兼容 panic=abort），unix 下文件模式 须为 0o600。TUI 层 须只调用 log 宏或 fastrace API，不得自行安装 Reporter。时间线栈 须为 fastrace；不得再依赖 tracing / tracing-subscriber。

    场景: 组合根单一观测出口
      当 读取观测后端装配
      那么 组合根恰一次装配且落 agent 日志目录
  @req:r1462
  规则: provider-raw-mapped-对照
    当 provider tracing 激活时，每次 provider HTTP 流 须在同一 fastrace 请求 span / request_id 下记录原始协议事件与映射后的 XyChunk 变体（Event），使 agent 能区分上游通道混写与适配器映射错误；记录 须只经 file-only Reporter 写入 agent 日志目录专用文件（禁止 stdout/stderr 与 ConsoleReporter），不得包含 Authorization 或 API-key 头值，且 不得经 script hook 分发。

    场景: 厂商原文映射对拍无头
      假如 mock 上游按正常完成脚本回放 Anthropic SSE
      当 以 io=truncated 的观测闸对 mock 上游驱动一次流式生成并耗尽全部事件
      那么 同一 llm.request span 上同时记录 raw 与 mapped 事件

  @req:r1463
  规则: provider-trace-闸门
    Provider tracing 在 cfg(debug_assertions) 下 须默认安装 Reporter，在 release 构建 须默认不安装；release 须经 XYLITOL_PROVIDER_TRACE 显式打开；tracing 未激活时 须避免对 SSE 载荷做昂贵序列化；新增跨层低频 span 须遵守同一闸门（关闸零/近零开销）。

    场景: 追踪门禁关发出无输出
      假如 mock 模型先 tool 后无 tool
      当 以未开启观测闸运行一次带工具调用的 agent 轮次
      那么 默认观测闸为关且轮次正常完成不出口任何 span
  @req:r1464
  规则: fastrace-单栈
    仓库观测时间线 须仅使用 fastrace；级别诊断 须使用 log 门面；Cargo 与 src 不得依赖 tracing 或 tracing-subscriber；不得引入 fastrace-tracing 兼容层。允许 fastrace-futures 等官方 companion（非 tracing 桥）。

    场景: fastrace单一栈
      当 读取观测栈依赖清单
      那么 仅用 fastrace 与 log 且无 tracing

  @req:r3006
  规则: rutis-loader-notice-level
    Host 不链接 rutis-bridge 时，rutis-loader 的 `LoaderService` 会产生 `ErrorKind::NotServedByName`。该提示 须降级为 debug 级，不得以 error 级污染 `xylitol::rutis` 日志；其余 rutis 异步错误 仍须保持 error 级。需要排查按名服务时 须经 `RUST_LOG=xylitol::rutis=debug` 显式打开。

    场景: loader 按名提示降为 debug
      假如 Host 未链接 rutis-bridge 且 loader 产生 NotServedByName
      当 写入 xylitol::rutis 日志
      那么 该提示为 debug 级且不产生 error 级记录

  @req:r1465
  规则: 低频 agent span
    当 provider tracing 激活时，一次用户触发的 agent 处理 须提供可关联的低频 fastrace span：根 agent.turn；每步 agent.iteration；模型流 llm.request（可与 request_id 对照）；可选 tool.execute；若发生会话 compaction 则 须另有 agent.compaction（挂于该 turn 下，或无 turn 时为独立根）。主路径子 span 须挂在 turn/iteration/compaction 父节点之下（共享 trace_id），不得在活跃 turn 下各自无关 random 根。agent.turn 结束时 须能区分正常完成与用户 abort（见本文件 轮次终态）。不得为每条 SSE / 每帧 TUI tick 安装无采样 span。默认 不得启用 OpenTelemetry/Jaeger 等外部导出 Reporter；远程 OTLP 仅可经独立 [otel] 配置 + feature otel 显式 opt-in（见本文件 otel远程出口显式启用），且不得写 stdout/stderr。

    场景: 厂商追踪关联跨度
      当 读取低频观测 span 定义
      那么 agent.turn 与每步 span 可关联

  @req:r3003
  规则: rutis-异步错误出口
    错误出口无独立转移函数
    Kernel 装配 rutis 根上下文时 须安装自定义 ErrorSink，把无人 await 的 rutis 错误经 log 门面写入既有 file-only 观测管线（target 固定为 xylitol::rutis）；须 NEVER 沿用默认 sink 直写 stderr。sink 须保留 ErrorKind 结构、不得把错误文本当作控制流判断，也不得与 log 后端重复输出。 由 kernel ErrorSink 单测覆盖，不单独扩 BDD step。

  @flow
  场景大纲: 观测后端装配推进

    例子:
      | 当前步骤 | 分支 | 下一步 | 元信息 |
      | 未装配 | 组合根装配 | 本地已就绪 | build=调试构建 |
      | 未装配 | 发布构建装配 | 闸已关闭 | build=发布构建 |
      | 闸已关闭 | 打开调试环境变量 | 本地已就绪 | build=发布构建 |
      | 闸已关闭 | 打开追踪环境变量 | 本地已就绪 | build=发布构建 |
      | 本地已就绪 | 打开远程OTLP出口 | 远程已就绪 | build=调试构建 |
      | 远程已就绪 | 关闭远程出口 | 本地已就绪 | build=调试构建 |
      | 本地已就绪 | 重新装配 | 未装配 | build=调试构建 |
      | 闸已关闭 | 重新装配 | 未装配 | build=发布构建 |

  @req:r1466
  规则: otel默认不出口
    未配置 [otel]、feature 缺省或 exporter=none 时，进程 不得向任何 OTLP 端点发送 traces；不得仅因存在 fastrace span 而隐式开启远程导出。

    场景: OTLP缺省空无跨度
      假如 mock 模型先 tool 后无 tool
      当 以未开启观测闸运行一次带工具调用的 agent 轮次
      那么 默认观测闸为关且轮次正常完成不出口任何 span
  @req:r1477
  规则: otel远程出口显式启用
    当 Cargo feature otel 启用且 AppConfig.[otel] exporter=otlp-http 且 endpoint（及所需认证头）合法时，组合根 须经 fastrace-opentelemetry OpenTelemetryReporter（或等价）将 fastrace span 导出为 OTLP/HTTP；protocol 须为 HTTP（binary 或 json），不得以 gRPC 作为 Langfuse 目标路径的默认或唯一选项。

    场景: OTLP配置武装报告器
      当 以合法 otlp-http 配置尝试构建 OTLP reporter
      那么 成功构建出可安装的 reporter
  @req:r1486
  规则: otel回退不阻塞
    OTLP exporter 构建失败、凭证缺失、feature otel 未启用、或配置不完整时，观测装配 须降级为不安装 OTLP Reporter（本地 file JSONL 闸仍独立），须将诊断写入 file-only 日志（若级别日志已开），不得因此使对话主路径启动失败。当 [otel] exporter 请求 otlp-http 而通道未生效（缺 endpoint/认证或构建失败）时，该事实 须经 LoadedResourcesSnapshot.obs_diag 在产品 loaded-resources 卡以单行 obs 诊断呈现；诊断内容 不得携带密钥或完整 env；exporter=none 显式关闭时 不得渲染提示。

    场景: OTLP坏端点回落返回带诊断
      当 以缺失 endpoint 的 otlp-http 配置尝试构建 OTLP reporter
      那么 构建安静返回 None 且产生 obs 诊断且不失败
  @req:r1487
  规则: 仅fastrace时间线
    OTLP 出口 须建立在 fastrace Reporter 之上（fastrace-opentelemetry）；Cargo 与 src 不得为该出口引入 tracing 或 tracing-subscriber；不得使用会打印到 stderr/stdout 的 ConsoleReporter 或 OTEL 调试打印破坏 TUI。
    场景: OTLP退出已构建时fastrace
      当 以合法 otlp-http 配置尝试构建 OTLP reporter
      那么 成功构建出可安装的 reporter

    场景大纲: OTLP出口装配矩阵
      假如 feature otel 启用为 <feature>，exporter 为 <exporter>，endpoint 与凭据解析为 <resolved>，reporter 构建为 <build>
      当 尝试构建 OTLP reporter
      那么 出口为 <outcome>

      例子:
        | feature | exporter  | resolved | build | outcome    |
        | 否      | otlp-http | 是       | 是    | 未装配     |
        | 是      | none      | 否       | 否    | 未装配     |
        | 是      | otlp-http | 否       | 否    | 未装配且诊断 |
        | 是      | otlp-http | 是       | 失败  | 未装配且诊断 |
        | 是      | otlp-http | 是       | 成功  | 已装配     |

  @req:r1488
  规则: 文件与OTLP双出口
    当本地 provider-trace FileReporter 与 OTLP Reporter 同时满足开启条件时，组合根 须使用 fan-out（或等价）同时投递同一批 SpanRecord；任一侧失败 不得静默关掉另一侧的既有闸门语义（OTLP 侧失败按 otel3 降级）。
    场景: 文件与OTLP扇出出
      假如 mock 模型先 tool 后无 tool
      当 以观测闸开启、会话 UUID 与收集槽运行一次带工具调用的 agent 轮次
      那么 agent.turn 根 span 携带等于会话 UUID 的 langfuse.session.id

  @req:r1489
  规则: 会话ID始终携带
    当低频观测 span 激活且当前会话 UUID 已知时，导出根 span（至少 agent.turn；以及无父 turn 时的独立 token.estimate 与独立 agent.compaction）须携带属性 langfuse.session.id，其值 须等于该会话 UUID；同 turn 子 span 须继承同一 trace 从而同属该 session；不得用 display name 替代 session id。

    场景: OTLP会话标识时轮次根无头
      假如 mock 模型先 tool 后无 tool
      当 以观测闸开启、会话 UUID 与收集槽运行一次带工具调用的 agent 轮次
      那么 agent.turn 根 span 携带等于会话 UUID 的 langfuse.session.id
  @req:r1490
  规则: 会话名可选
    当用户已为当前会话设置 display name 时，上述根 span 须额外携带 langfuse.trace.metadata.session_name（值为该 display name）；未设置 name 时 不得写入该属性；后期命名 须只影响后续 span，且 不得改变 langfuse.session.id。

    场景: OTLP会话名称元数据无头
      假如 mock 模型先 tool 后无 tool
      当 以带 display name 的会话身份运行一次 agent 轮次
      那么 根 span 携带 session_name 元数据
      当 以无 name 的会话身份运行一次 agent 轮次
      那么 根 span 不写 session_name 属性
  @req:r1491
  规则: Langfuse观测类型
    当低频观测 span 激活时：llm.request 须标记 langfuse.observation.type=generation 并携带模型名 langfuse.observation.model.name（不得再额外写入等价的 gen_ai.request.model 或裸 model）；agent.turn 与 agent.iteration 须标记 type=agent；tool.execute 须标记 type=tool；agent.compaction 与 loop.middleware 须标记 type=span；默认 不得在 observation 上附带完整 prompt/completion 载荷（敏感 I/O 仅可经显式后续档开启）。

    场景: OTLP观测类型无头
      假如 mock 模型先 tool 后无 tool
      当 以观测闸开启运行一次带工具调用的 agent 轮次
      那么 agent.span 为 agent 且 tool.execute 为 tool
      并且 不写 gen_ai 等价键
  @req:r1492
  规则: 生成用量
    当低频观测 span 激活且 llm.request 流以带 usage 的 Done 结束时，该 generation span 须携带 langfuse.observation.usage_details（JSON：input/output/total，可选非零 cache 字段）；不得再额外写入 gen_ai.usage.*（与 usage_details 同映射且 inclusive 语义冲突）；无 usage 时 不得伪造零用量属性。
    场景: 生成跨度携带模型泳道
      假如 mock 模型先 tool 后无 tool
      当 以观测闸开启运行一次带工具调用的 agent 轮次
      那么 全部主路径 span 携带 xylitol.obs.lane=llm

  @req:r1467
  规则: 观测IO档位
    AppConfig.[otel].observation_io 缺省或 none 时 不得写入 langfuse.observation.input/output；仅当配置为 truncated 或 full 且 span 闸激活时，llm.request generation 须按该档写入 observation I/O；I/O 附着 须在流结束（任意 Done）或 span 提前结束时发生，不得仅依赖 Done 携带 usage；不得因 observation_io 未配置而改变 otel1（默认不出口） 默认不出口语义。

    场景: OTLP观测IO档无头
      假如 mock 模型先 tool 后无 tool
      当 以 io=none 的观测闸运行一次带工具调用的 agent 轮次
      那么 任何 span 都不带 observation input 或 output
      当 以 io=truncated 的观测闸运行一次带工具调用的 agent 轮次
      那么 tool.execute 带参数与结果摘要且 agent.turn 带提示预览
  @req:r1468
  规则: 轮次span树
    当低频观测 span 激活且发生一次用户触发的 agent 处理时，该次处理 须导出为以 agent.turn 为根的同一 fastrace/OTel trace；agent.iteration、llm.request、tool.execute 须作为该根的后代并共享同一 trace_id、经 parent_span_id（或等价）挂接；若该 turn 内实际执行了 compaction，则 agent.compaction 须同为该根后代并共享 trace_id；不得在活跃 agent.turn 下将上述主路径 span 各自以无关的 SpanContext::random 根 span 导出。

    场景: OTLP轮次跨度树无头
      假如 mock 模型先 tool 后无 tool
      当 以观测闸开启运行一次带工具调用的 agent 轮次
      那么 iteration、tool 与 token.estimate 均为 turn 根的后代并共享 trace_id
  @req:r1469
  规则: 产品span名
    当低频观测 span 激活时，OTLP/Langfuse 导出名 须使用产品词汇：agent.turn（根）、agent.iteration、llm.request、tool.execute；若发生 compaction 则 须使用 agent.compaction；不得再以 react.stream、react.turn 或 provider.request 作为导出名。

    场景: OTLP产品跨度名称无头
      假如 mock 模型先 tool 后无 tool
      当 以观测闸开启运行一次带工具调用的 agent 轮次
      那么 导出名全部为产品词汇（含 token.estimate）且无旧名
  @req:r1470
  规则: token估算父span
    当低频观测 span 激活时：若存在活跃 agent.turn 上下文，token.estimate 须作为该 turn 的子 span；若不存在 turn 上下文（真·闲置路径：换叶/resume/显式刷新等），token.estimate MAY 为独立根 span 且在 session 已知时 须携带同一 langfuse.session.id；不得伪造父 turn。对同一次 TurnSettled settlement，须至多导出一个 token.estimate；不得在 turn 刚结束后仅为 footer stream-close 兜底再开 SpanContext::random 独立根。

    场景: 空闲结算独立根
      假如 观测闸开启且绑定会话身份
      当 以闲置路径结算一次 token 估计
      那么 token.estimate 为独立根且携带会话 id

  @req:r1471
  规则: 工具观测IO档位
    AppConfig.[otel].tool_observation_io 缺省或 none 时 不得在 tool.execute 上写入 langfuse.observation.input/output；仅当配置为 truncated 或 full 且 span 闸激活时，tool.execute 须在结果落定后按该档写入参数与结果摘要；不得与 observation_io 合并为同一配置键；不得因 tool_observation_io 未配置而改变 otel1（默认不出口） 默认不出口语义。

    场景: 工具IO档已截断仅工具
      假如 mock 模型先 tool 后无 tool
      当 以 io=none 且 tool_io=truncated 的观测闸运行一次带工具调用的 agent 轮次
      那么 tool.execute 带参数与结果摘要而其余 span 无 observation I/O
  @req:r1473
  规则: 请求体作为生成输入
    当 observation_io 为 truncated 或 full 且 span 闸激活时，llm.request generation 的 langfuse.observation.input 须优先来自 adapter 发出前的完整 request JSON（按同档硬顶截断）；不得仅依赖名为 response.json、chat.completion.json 或 message.json 的 raw 事件才缓冲请求体；流式路径 须同样可带 input。

    场景: OTLP生成输入适配器捕获无头
      假如 mock 上游按正常完成脚本回放 Anthropic SSE
      当 以 io=truncated 的观测闸对 mock 上游驱动一次流式生成并耗尽全部事件
      那么 llm.request 携带来自适配器 HTTP 前捕获的观测输入

  @req:r1474
  规则: 生成中止收尾
    生成收口以 @req 场景「OTLP生成中止刷出无头」为可执行真源
    当低频观测 span 激活且 llm.request 在未见成功 Done 的情况下提前结束（用户 abort 或等价 drop 流）时：若 observation_io ≠ none，generation 须仍按档 flush 已缓冲的 input/output；该 generation 须携带 langfuse.observation.level=ERROR 与 langfuse.observation.status_message=aborted；不得因此伪造 usage_details。

    场景: OTLP生成中止刷出无头
      假如 mock 上游仅回放半程 SSE 后挂起
      当 流式生成收到首个文本增量后放弃该流
      那么 llm.request 以 ERROR/aborted 收口并按档 flush 输入输出且不伪造 usage

  @req:r1475
  规则: 并行工具span
    当低频观测 span 激活且 barrier_parallel 并行窗内并发执行多个工具时，各 tool.execute 须仍为同一 agent.iteration（进而同一 agent.turn）的子 span 并共享 trace_id；须携带可区分的 tool_id（及可选 tool_batch.mode / tool_batch.barrier_index）；不得为并发工具各自创建无关的 SpanContext::random 根 span；并发任务 须使用扇出前捕获的显式 parent，不得依赖全局 parent slot 的竞态读写。由单测或 obs 窄读覆盖，不得为静态存在性单独扩 BDD step。
    场景: 并行工具共享轮次树
      假如 mock 模型先 tool 后无 tool
      当 以观测闸开启运行一次带工具调用的 agent 轮次
      那么 iteration、tool 与 token.estimate 均为 turn 根的后代并共享 trace_id

  @req:r1476
  规则: 压缩span
    当低频观测 span 激活且实际执行会话 compaction（manual / threshold / overflow）时，须导出名为 agent.compaction 的 fastrace span，且 langfuse.observation.type 须为 span；「实际执行」须定义为已通过 prepare_compaction（或等价门闸）之后的压缩尝试——prepare 早退（无可摘要历史 / Already compacted 等）不得导出 agent.compaction；若存在活跃 agent.turn，该 span 须为其子 span 并共享 trace_id；若不存在 turn 上下文，须可为独立根且在 session 已知时携带同一 langfuse.session.id；须携带诚实 reason（manual|threshold|overflow）与 xylitol.obs.lane=llm，结束时 须能暴露 will_retry / aborted 或失败 status（或等价属性）；默认 不得将压缩摘要全文写入 langfuse.observation.input/output；观测闸关闭时 须为零/近零开销。由单测（SpanCollectScope）覆盖，不得为静态存在性单独扩 BDD step。不得改变 XyEvent CompactionStart/End 的面语义。

    场景: 压缩跨度越过准备
      当 以观测闸开启并触发一次会话压缩
      那么 导出 agent.compaction 且 type 为 span 并携带原因与 obs lane
  @req:r1478
  规则: 轮次终态
    轮次终态以 @req 场景「轮次正常完成不错误」为可执行真源
    当低频观测 span 激活时，agent.turn 结束 须暴露可过滤终态：若该轮因用户 abort（或等价 cancel 令牌）提前结束，须携带 langfuse.observation.level=ERROR 与 langfuse.observation.status_message=aborted（或等价）；若该轮正常完成，不得将 turn 标为 ERROR/aborted。本 req 不强制细分模型/工具 error 类（可 follow-up）。由单测覆盖，不得为静态存在性单独扩 BDD step。

    场景: 轮次正常完成不错误
      假如 mock 模型先 tool 后无 tool
      当 以观测闸开启运行一次带工具调用的 agent 轮次
      那么 agent.turn 不携带 ERROR 或 aborted 终态

  @req:r1479
  规则: token估算结算一次
    当低频观测 span 激活且完成一次 TurnSettled（无随后 AfterCompaction 失效）时，导出的 token.estimate span 计数 须为 1 且挂在该 agent.turn 下；不得再出现同秒同 tokens 的第二 token.estimate（含独立根）。由 SpanCollectScope 或 provider-trace 窄读覆盖，不得为静态存在性单独扩 BDD step。

    场景: 结算单一词元估算
      假如 mock 模型先 tool 后无 tool
      当 以观测闸开启运行一次带工具调用的 agent 轮次
      那么 token.estimate 恰好导出一次
  @req:r1480
  规则: LLM观测泳道
    当低频观测 span 激活时，LLM/agent 主路径导出名 agent.turn、agent.iteration、llm.request、tool.execute、过 prepare 的 agent.compaction、以及 settlement 路径的 token.estimate 须携带属性 xylitol.obs.lane=llm，供 Collector 或直连消费端过滤；该属性 不得写入 XyEvent / hooks；不得用 xylitol.signal 作为同义属性名。直连 Langfuse 时，本属 infra 的门闸早退 不得伪装为上述 LLM 语义 span（见 otel19（prepare 前门闸））。由单测覆盖，不得为静态存在性单独扩 BDD step。

    场景: OTLP观测泳道模型无头
      假如 mock 模型先 tool 后无 tool
      当 以观测闸开启运行一次带工具调用的 agent 轮次
      那么 全部主路径 span 携带 xylitol.obs.lane=llm
  @req:r1481
  规则: 每次生成会话ID
    当低频观测 span 激活且两路（或以上）绑定不同会话 UUID 的处理重叠进行时，各路导出的根 span 与该路 llm.request 须携带自己那次处理所绑定会话的 langfuse.session.id；不得因共享进程级会话槽而被另一路中途 bind 覆盖。本 req 不改变「值为 xylitol 书签 UUID」的语义。由包内/观测单测覆盖，不得单独扩 BDD step。
    场景: 会话标识每重叠处理
      假如 mock 模型先 tool 后无 tool
      当 以观测闸开启、会话 UUID 与收集槽运行一次带工具调用的 agent 轮次
      那么 agent.turn 根 span 携带等于会话 UUID 的 langfuse.session.id

  @req:r1482
  规则: 处理级整树会话ID
    当低频观测 span 激活且一次处理（绑定某会话 UUID 的 generate / compaction）导出任意低频观测 span（agent.turn、agent.iteration、llm.request、tool.execute、loop.middleware、过 prepare 的 agent.compaction、token.estimate、react.error、tool.error，含 compaction summarizer 发起的 llm.request）时，这些 span 的 langfuse.session.id 须全部等于该次处理所绑定会话的书签 UUID；重叠处理下 不得在 span 创建时读进程级会话槽，不得因他路 bind 或 reader 物化改写槽而串入其它会话 id。无活动 turn 上下文的闲置路径（如 slash compaction）MAY 以槽为回退。本 req 不改变「值为书签 UUID」的语义。由单测覆盖，不得单独扩 BDD step。
    场景: 整棵树一会话标识
      假如 mock 模型先 tool 后无 tool
      当 以观测闸开启、会话 UUID 与收集槽运行一次带工具调用的 agent 轮次
      那么 agent.turn 根 span 携带等于会话 UUID 的 langfuse.session.id

  @req:r1483
  规则: 观测槽默认仅身份
    进程级观测槽 须仅作为「默认身份」供无 options 的闲置回退（remote count、无快照的 HTTP hooks、无 options 的 ProviderRequestTrace）与测试使用；materialized 会话（turn / iteration / tool / compaction / generate）须使用运行时自持的会话事实快照，不得在 span 创建时读该槽。bind / switch_session 不得写该槽（c2843 Phase B 移除 obs_slot_writes 门：读者结构上不触达写入路径），槽仅由显式 writer 事件（rename、会话恢复）更新；读者物化前后槽内容 须不变。无活动 turn 上下文的闲置路径 MAY 以槽为回退。由单测覆盖（switch 不写槽 + 快照归因），不得单独扩 BDD step。
    场景: 观测槽已写按写者路径
      当 以观测闸开启并触发一次会话压缩
      那么 导出 agent.compaction 且 type 为 span 并携带原因与 obs lane

  @req:r1918
  规则: 按所有者收集
    当收集低频观测 span 断言时（SpanCollectScope），须按处理所有者的会话身份（xylitol.session.id）过滤后再断言，不得将并行其他观测源（其它会话 / init_logging 式槽更新者）产出的外来 span 纳入断言面；owner 无会话身份时为闲置路径，其 span MAY 不携带 xylitol.session.id。本 req 使 in-process 并行收集确定化（与 r1481/r1482/r1483 的 owner 归因不变式同源）。
    场景: 所有者限定OTLP断言
      假如 mock 模型先 tool 后无 tool
      当 以观测闸开启、会话 UUID 与收集槽运行一次带工具调用的 agent 轮次
      那么 agent.turn 根 span 携带等于会话 UUID 的 langfuse.session.id

  @req:r1484
  规则: 双身份与fork边
    当低频观测 span 激活且当前 xylitol session UUID 已知时，一次处理导出的低频观测 span（覆盖范围与 otel24（低频 span 范围） 相同）须携带 xylitol.session.id，其值 须等于该 session UUID；langfuse.session.id 须等于 xylitol.session.id，不得改成发给 LLM 通道的会话身份。xylitol.session.llm_gateway_session_id 须仅在该 span 所对应的 LLM 请求实际向通道呈报了会话身份时写出，且值 须等于该次呈报值；未呈报 不得写该键；不得用 xylitol.session.id 占位。当该 session 由 fork 产生且会话头记录了父 session 与切点条目时 须写出 xylitol.session.parent_session_id 与 xylitol.session.fork_at_entry_id（切点为 fork 时所选条目 id，含 Before 切位时未拷入子会话的那条）；无父或切点未知则 不得写对应键。无处理快照的闲置路径 MAY 省略树边两键。由单测覆盖，不得单独扩 BDD step。
    场景: 双会话身份键
      假如 mock 模型先 tool 后无 tool
      当 以带 display name 的会话身份运行一次 agent 轮次
      那么 根 span 携带 session_name 元数据
      当 以无 name 的会话身份运行一次 agent 轮次
      那么 根 span 不写 session_name 属性

  @req:r1485
  规则: 压缩跳过span
    当低频观测 span 激活且会话 compaction 的 prepare_compaction 门闸早退（无可摘要历史 / Already compacted 等；auto 静默路径与 manual 路径皆然）且会话身份已知时，须导出名为 agent.compaction.skipped 的轻量 span：须携带跳过原因（skip_reason）与该会话的 langfuse.session.id / xylitol.session.id；不得使用 agent.compaction 名（otel19（prepare 前门闸） 保留予过 prepare 的尝试），不得携带 xylitol.obs.lane=llm，不得伪装 LLM 语义（otel22（compaction 跳过））；auto 早退 不得因此发出 CompactionEnd；auto 预检 须仅发生在 Settle（或 overflow 错误收尾），不得在工具续跑的 iteration 关闭时导出 skipped；存在活跃 agent.turn 时 MAY 为其子 span；无活跃会话（无可附的会话身份）MAY 省略；观测闸关闭时 须为零/近零开销。由单测（SpanCollectScope）覆盖，不得为静态存在性单独扩 BDD step。
    场景: 已跳过压缩单一估算
      当 以观测闸开启并触发一次会话压缩
      那么 导出 agent.compaction 且 type 为 span 并携带原因与 obs lane
  @req:r3068
  规则: otel默认服务名
    未配置 otel.service_name（缺省、空或仅空白）时，OTLP resource 的 service.name 必须为 XYlitol；显式配置必须原样使用。不得把 instrumentation scope 或日志 target 改成产品展示名。由单测覆盖，不得单独扩 BDD step。
