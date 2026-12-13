# language: zh-CN
# purpose: 请求级上下文：本轮请求可携带前序消息与 system 覆盖，作为种子历史运行，不写会话。

功能: agent-run-context

  @req:r3364
  规则: 请求上下文装配
    请求级上下文装配 须读取请求并判定来源：携带前序 user/assistant/toolResult 消息时以请求上下文为种子历史，未携带时从会话加载历史；有上下文时 不得 从会话加载历史。

    场景: 上下文作为种子
      假如 请求携带两条前序消息
      当 运行一轮
      那么 模型收到的历史以这两条消息开头

    场景大纲: 种子历史来源判定
      假如 本轮请求 <请求内容>
      当 运行一轮并组装历史
      那么 <历史来源>

      例子:
        | 请求内容 | 历史来源 |
        | 携带前序 user 或 assistant 或 toolResult 消息 | 以请求上下文为种子历史 |
        | 未携带前序消息 | 从会话加载历史 |

  @req:r3365
  规则: seed-not-persisted
    请求上下文 不得 写入会话日志；本轮 user 与 assistant 必须 照常写入。

    场景: 上下文不落盘
      假如 请求携带一条前序 assistant 消息
      当 运行一轮并检查会话条目
      那么 会话不含该前序消息且含本轮 user 与 assistant

    场景大纲: 请求上下文落盘判定
      假如 本轮结束并检查 <条目类别>
      当 会话落盘
      那么 <落盘处置>

      例子:
        | 条目类别 | 落盘处置 |
        | 请求携带的前序消息 | 不写入会话日志 |
        | 本轮 user parts | 照常写入会话 |
        | 本轮 assistant 结果 | 照常写入会话 |

  @req:r3366
  规则: system-override
    请求可覆盖 system prompt；覆盖值 必须 经生成选项传给模型，不得 作为 user 消息写入历史。

    场景: 系统提示覆盖
      假如 请求携带 system prompt 覆盖
      当 运行一轮并检查生成选项
      那么 生成选项使用覆盖值且历史无 system 角色行

  @req:r3367
  规则: current-turn-persisted
    有请求上下文时，本轮 user parts 与 assistant 结果 必须 写入会话；空 assistant 可按现有语义处理。

    场景: 本轮仍落盘
      假如 请求携带上下文与一条新 user 消息
      当 运行完成
      那么 会话包含新 user 与本轮 assistant
