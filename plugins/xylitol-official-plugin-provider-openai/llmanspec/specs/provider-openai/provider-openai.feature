# language: zh-CN
# purpose: "官方方言插件：OpenAI 兼容 / Anthropic Messages HTTP，词表在 xylitol-plugin-sdk。"
# 图声明: 本 spec 的图谱只示主干方向，具体行为由单测覆盖。

功能: provider-openai

  @req:r1536
  规则: workspace-包边界
    仓库 须 提供 workspace 成员包 plugins/xylitol-official-plugin-provider-openai 与 plugins/xylitol-official-plugin-provider-anthropic，作为 client 到上游 LLM 的方言接线；两包 不得 依赖主 crate xylitol，不得 互相 use。
  @req:r1546
  规则: 包内模块划分
    OpenAI 方言插件 须 含 Responses/Completions 接线、usage 归一化与 WirePolicy；Anthropic 方言插件 须 含 Messages 接线。词表形状（DTO / accounting 启发式）须 落在 xylitol-plugin-sdk。
  @req:r1557
  规则: 包内-DTO-独立
    对外流式与消息类型 须 使用 plugin-sdk 词表（如 XyLlmMessage / XyChunk / XyUsage，即 XyLlmMessage / XyChunk）；该 DTO 须 仅表达发给模型的形状，不得 再定义与主仓 Env 平行的 bashExecution / compactionSummary / branchSummary / custom 等会话环境角色；方言插件 不得 依赖主仓 xylitol。
  @req:r1560
  规则: provider-实现迁入
    OpenAI 兼容（Responses 与 Completions）须 以 xylitol-official-plugin-provider-openai 为实现归属；Anthropic Messages 须 以 xylitol-official-plugin-provider-anthropic 为实现归属；方言 须 直接 impl XyModel。主仓 不得 保留与包并行的第二套完整 adapter 实现体（允许组合根装配）。
  @req:r1537
  规则: vendor-sdk-first
    OpenAI 兼容路径（Responses、Completions）与 Anthropic 兼容路径（Messages）须 优先经厂商官方 Rust SDK Client 接线；hooks 须 经 SDK middleware（或文档化等价扩展点）接入且保持可移植 HeaderBag/JSON body 语义；新兼容端 须 以新 adapter/配置扩展（开闭），不得 为每个网关分叉改 AgentMessage 或 ReAct；省略 api 时 OpenAI 兼容默认 须 为 Responses，显式 openai-completions 须 可选。
  @req:r1538
  规则: thinking-params-in-request-body
    方言插件在组装 OpenAI Responses / Completions 与 Anthropic Messages 请求体时 须 消费已解析的 thinking 参数：Responses 用 reasoning.effort；Completions 在 compat=generic 时用 reasoning_effort，compat=deepseek 时用 thinking.type（及可选 reasoning_effort）；Anthropic 在 compat=generic 时用 thinking budget（enabled + budget_tokens），compat=deepseek 时仅 thinking.type=enabled 且 不得 发送 budget_tokens；level 为精确 off 或映射为 null 时 须 省略对应字段（或显式 disabled）；用户 map 字符串 须 覆盖内置默认；识别内置档名（含关档 off 与 Anthropic 预算档）时 须 精确匹配配置/请求中的档名字面量，不得 因仅大小写或 trim 差异把 HIGH 等当成 high；不得 在无 map/默认时伪造未知厂商字段。

    场景: 思考参数按族与兼容
      当 以 medium 与 off 档解析请求 thinking 并注入各族请求体
      那么 Responses 用 reasoning.effort 且 Completions 随 compat 分流且 Anthropic 随 compat 分流且 off 档省略字段
  @req:r1555
  规则: thinking-level-resolve-exact
    resolve_thinking_for_request（或等价）对 level 与 thinking_level_map 键 须 精确查找；无 map 时 OpenAI 须 将当前 level 原串作为 effort（精确 off 则省略）；Anthropic 无 map 时仅当 level 精确等于内置名时使用内置预算，否则 须 可观测失败。由包内单测覆盖，不得 为大小写拒绝单独扩 BDD step。
  @req:r1556
  规则: provider-http-bounded
    provider HTTP 客户端 须 有连接超时与请求级等待界：流式请求以 chunk-gap idle 上界判定挂起（任何入站字节重置计时）；非流式请求有总时长上界；到期返回可分类超时错误并释放连接。
  @req:r1539
  规则: assistant-stream-toolcall-lifecycle
    Responses、Completions 与 Anthropic Messages 的流式路径 须 将原生工具调用映射为 XyChunk 的 ToolCallStart / ToolCallDelta / ToolCallEnd 生命周期：在首个可判别的工具相关上游事件后 须 发出 ToolCallStart（或同轮首次 ToolCallDelta 前已有 Start）；参数 JSON 片段 须 经 ToolCallDelta 增量发出且携带 parse_streaming_json 渐进 args；完整参数 须 在块结束时经 ToolCallEnd 发出。不得 仅在 finish_reason / output_item.done / message stop 才首次暴露工具意图。不得 在核心路径解析文本通道伪工具 XML。

    @state
    场景大纲: 请求生命周期流转

      例子:
        | 当前 | 触发 | 目标 |
        | [开始] | 组装请求头 | 请求头就绪 |
        | 请求头就绪 | 组装请求体 | 请求体就绪 |
        | 请求体就绪 | 发送请求 | 等待响应 |
        | 等待响应 | 收到响应头 | 流式接收 |
        | 等待响应 | 非流式完整响应 | [结束:完成] |
        | 等待响应 | 连接或总时长超时 | [结束:超时] |
        | 流式接收 | 工具相关上游事件 | 工具调用流式 |
        | 工具调用流式 | 参数 JSON 片段 | 工具调用流式 |
        | 工具调用流式 | 块结束 | 流式接收 |
        | 流式接收 | 流正常结束 | [结束:完成] |
        | 流式接收 | chunk-gap 超时 | [结束:超时] |
        | 流式接收 | 上游错误 | [结束:错误] |

    场景: Responses工具调用流之前完成
      假如 Responses SSE 含 function_call 的 output_item.added 与多帧 function_call_arguments.delta 后才有 output_item.done
      当 映射为 XyChunk 流
      那么 首个 args delta 之前或当时已有 ToolCallStart 且存在至少一次 ToolCallDelta 早于对应 ToolCallEnd
  @req:r1540
  规则: parse-streaming-json
    包 须 提供 parse_streaming_json（或等价）：对不完整工具参数 JSON 尽最大努力解析为 serde_json::Value，非法中间态 不得 panic，可回退为空对象。

    场景: 部分参数对象
      假如 输入残缺工具参数 JSON
      当 调用 parse_streaming_json
      那么 返回 Value 且不 panic
  @req:r1541
  规则: responses-input-align-pi
    组装 OpenAI Responses 请求体时：XyGenerateOptions.system_prompt 非空 须 每请求前置 input 项，thinking_level 非 off 时 role 为 developer，否则为 system；assistant 历史回放 须 仅将 Text 部分写入 output_text；Thinking 有合法 JSON thinkingSignature 时 须 解析为 reasoning item 按现网顺序推入 input（同轮排在 assistant text / function_call 之前），此为唯一默认全量回放；无 signature 或非法 JSON 时 须 省略该 Thinking 且 不得 并入 output_text，不得 用展示用 thinking 文本冒充可回放 signature。Anthropic 须 经 body.system 消费同一 options.system_prompt。

    场景: Responses系统作为developer
      假如 Responses 组装且 system_prompt 非空且 thinking_level 为 medium
      当 转换为 input items
      那么 首项 role 为 developer 且 content 为 system_prompt

    场景: Responses思考不于输出文本
      假如 assistant 含 Thinking 无 signature 与 Text
      当 转换为 Responses input
      那么 output_text 仅含 Text 且无 Thinking 正文
  @req:r1542
  规则: responses-reasoning-lifecycle-align-pi
    组装 OpenAI Responses 请求体时 须 设置 store 为 false，且每个 tool 项 须 设置 strict 为 false；thinking_level 非 off 时 须 在 reasoning 对象写入 summary（默认 auto）；compat 允许时 须 设置 include 含 reasoning.encrypted_content，compat=deepseek（或文档化等价拒绝 include 的轮廓）时 不得 发送该 include。流式或非流式收到完整 reasoning output item 时 须 将其 JSON 写入 Thinking 的 thinkingSignature（经 ThinkingEnd 或文档化等价 chunk 交给调用方）；若流式 output_item.done 中缺非空 encrypted_content 而随后 response.completed 或 response.incomplete 的 response.output 同 id 项带有，须 在落盘材料最终确定前回填进 thinkingSignature（可再发 ThinkingEnd）；不得 仅累积 reasoning 文本而不保留可回放 signature；不得 伪造 encrypted_content。默认路径 须 对齐上述字段。

    场景: Responses正文存储严格摘要包含
      假如 Responses 组装且 thinking_level 为 medium 且 tools 非空
      当 构建请求体
      那么 store 为 false 且每个 tool 的 strict 为 false 且 reasoning.summary 存在且 include 含 reasoning.encrypted_content

    场景: Responses推理项设置思考签名
      假如 Responses 流或非流输出含完整 type=reasoning 的 output item
      当 映射为 XyChunk
      那么 存在带 thinkingSignature 的 Thinking 终态（ThinkingEnd 或等价）且 signature 可 JSON 解析为该 reasoning item
  @req:r1544
  规则: responses-error-message-surface
    OpenAI Responses 适配器在将上游错误映射为 XyError 时，若错误串含嵌入 JSON（如 content:{...}）且其中 error.message 可读，须 将该 message（可 附 type）暴露在错误文案中；不得 仅因 error.code 为整数导致 SDK 反序列化失败而只展示 deserialize 噪音、掩盖 upstream overflow 等原文。

    场景: Responses错误内嵌消息表面
      当 格式化含嵌入 JSON 的 Responses 上游错误
      那么 错误文案暴露嵌入的 error.message 而非反序列化噪音
  @req:r1545
  规则: wire-policy-defaults-rs
    OpenAI 方言插件 须 提供 WirePolicy（或等价）类型，含 compat 与仅 API req/resp 的 extra_policy；未暴露策略默认值的唯一真源 须 为包内 defaults.rs（或等价纯常量模块）与命名轮廓构造；WirePolicy::default() 须 只组合该默认板。compat 默认 须 为 generic，并 须 提供 deepseek 命名轮廓；extra_policy 的 prompt_cache_usage 须 默认 true，prompt_cache_key 与 previous_response_id 须 默认 false。不得 经自由形式 extra_policy YAML 或业务路径散落 env::var 提供这些默认。单测 可 用结构体字面量覆盖。由包内单测覆盖，不得 为静态默认单独扩 BDD step。
  @req:r1547
  规则: wire-extra-policy-scope
    extra_policy 须 仅表达 API 请求组装与响应解析/维持相关布尔（至少含 prompt_cache_usage、prompt_cache_key、previous_response_id）；不得 将 tool_search、defer_loading、状态栏等 agent/ContextPolicy 能力塞进 WirePolicy；不得 增加 reasoning_replay 或 Strip/BestEffort 类回放模式字段。适配层在对应位为 false 时 不得 假装第一语言（官方）wire 语义（例如不得假定必有 cached_tokens 或可安全发 previous_response_id）。由单测/文档场景覆盖，不得 为范围声明单独扩 BDD step。
  @req:r1548
  规则: first-language-vs-dialect
    产品与桥接叙事 须 区分第一语言（厂商原生 API）与方言（他方实现该协议形状，如 DeepSeek 实现 openai-responses）。可识别 AdapterKind/api 字符串（openai-responses、openai-completions、anthropic-messages）选择协议族；不得 把第一语言称作方言。方言端默认走 compat=generic 的保守 WirePolicy，可经命名 compat 轮廓切换。由文档与单测约定覆盖，不得 单独扩 BDD step。
  @req:r1549
  规则: responses-prompt-cache-read-tri-state
    Responses usage 映射 须 提供可区分的 Prompt Cache 读数三态（名以实现为准，如 PromptCacheRead）：NotApplicable（expects_prompt_cache_usage 为 false）、NotReported（期望但 JSON 无 cached_tokens 细节）、Tokens(n)（含 n=0）。XyUsage.cache_read（或等价）可 保留为派生 u64（仅 Tokens(n)→n，其余→0）供 accounting。不得 将「字段缺失」映射为「命中 0」。由包内单测覆盖，不得 单独扩 BDD step。
  @req:r1550
  规则: prompt-cache-usage-obs-honesty
    当 ProviderRequestTrace（或等价）激活并附着 usage 时，须 将 Prompt Cache 三态透出到观测属性（Langfuse/trace 自定义 property 或等价）；langfuse.observation.usage_details 中的 cache_read 数字 须 仅在 Tokens(n) 语义下写入。不得 在 NotReported 或 NotApplicable 时写入 cache_read:0 冒充已回报命中。由包内单测覆盖，不得 单独扩 BDD step。本 req 不要求 TUI 固定区。
  @req:r1551
  规则: responses-assembler-sole-body
    包 须 提供 ResponsesAssembler（或等价）作为构造 openai-responses 请求 JSON body 的唯一业务布局入口：消费投影后的 XyLlmMessage、工具 schema、XyGenerateOptions 与 WirePolicy；默认档 须 等价于既有 assemble_responses_body / prepend_system_prompt_item / apply_responses_wire_policy 行为（允许规范化后比较）。Adapter 内 不得 二次重排业务布局（WirePolicy 字段子集差异除外）。单测 可 用不同 WirePolicy 字面量覆盖证明字段集 diff。由包内 golden/单测覆盖，不得 单独扩 BDD step。
  @req:r1552
  规则: responses-reasoning-full-replay-only
    从 session 形 XyLlmMessage（含 thinkingSignature）经 ResponsesAssembler 重建 input 时，回放策略 须 仅为全量回放：有合法 signature 则原样推入 reasoning item；不得 提供 Strip/BestEffort 产品旋钮或 ExtraPolicy 回放模式枚举；空字符串 encrypted_content 的 signature 须 仍整包回放。由包内 golden/单测覆盖，不得 单独扩 BDD step。
  @req:r1553
  规则: responses-reasoning-encrypted-backfill
    流式 Responses 路径在 response.completed 或 response.incomplete 时，若能按 reasoning id 将终端 output 中的非空 encrypted_content 合并进先前 ThinkingEnd 的 thinkingSignature，须 在随后的 Done 之前发出更新后的 ThinkingEnd（或文档化等价）；主路径 不得 因缺 encrypted 而崩溃。由包内合成 SSE 单测覆盖，不得 单独扩 BDD step。
  @req:r1554
  规则: responses-assemble-prefix-idempotent
    对同一 Vec<XyLlmMessage>、同一 XyGenerateOptions（含 system_prompt）、同一 tools schema 与 WirePolicy，ResponsesAssembler 构造的 openai-responses 请求体中业务布局（至少 input 项序列与 tools）须 规范化后幂等：连续组装两次相等；消息经 serde 或 JSONL 行往返后再组装 须 仍得相等前缀。不得 因仅序列化往返而重排或改写历史 input。由包内单测覆盖，不得 单独扩 BDD step。
  @req:r1903
  规则: deepseek-prompt-cache-read-mapped
    命名轮廓 compat=deepseek 在解析上游 usage 时 须 把已出现的 Prompt Cache 读数映射为 Tokens(n)：Responses 认 input_tokens_details.cached_tokens；Completions 优先 prompt_cache_hit_tokens，否则 prompt_tokens_details.cached_tokens。不得 仅因方言而标 NotApplicable 从而丢掉这些字段。缺字段且轮廓期望缓存读数时 须 为 NotReported，不得 写成命中 0。encrypted include 与 previous_response_id 仍按该轮廓省略。由包内单测覆盖，不得 单独扩 BDD step。
  @req:r1558
  规则: generate-obs-session-snapshot
    适配器一次 generate（流式或非流）的观测会话身份 须 来自该次调用携带的快照（与 generate 选项或等价入参绑定）；OpenCode 会话归因 header 与 llm.request 上的 langfuse.session.id 须 使用该快照。不得 在请求进行中读取可被其它并发 generate 覆盖的进程级会话槽作为权威源。由包内单测覆盖，不得 单独扩 BDD step。
