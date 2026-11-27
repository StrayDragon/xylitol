# language: zh-CN
# purpose: Provider 集成 — API key 解析、模型注册表集成与 OpenAI/Anthropic provider 构造。Attribution headers、OAuth 存储与非 OpenAI/Anthropic provider 集成在 1.0.0 前不在范围内。

功能: test-provider-integration

  @req:r1824
  规则: provider-registration
    System 须支持 provider 注册，含可配置 API keys、base URLs、headers 与 adapter api type，适用于 OpenAI 兼容与 Anthropic provider。

    场景: 厂商登记配置
      当 读取 provider 注册配置
      那么 支持密钥与地址与请求头
  @req:r1821
  规则: config-value-parser
    System 须提供配置值解析（resolve_from_env / resolve_value），解析 literal、env-var template 与 shell-command 配置值。

    场景: 配置值解析器边界
      当 读取配置值解析机制
      那么 支持字面与环境模板解析
  @req:r1822
  规则: env-var-interpolation
    配置值解析 须插值 $VAR、${VAR} 与 ${VAR:-default} 环境变量引用。

    场景: 环境变量变量插值分支
      当 读取环境变量插值能力
      那么 支持变量引用与默认值
  @req:r1823
  规则: shell-command-execution
    配置值解析 对以 ! 为前缀的命令 须以 10 秒超时执行并在进程生命周期内缓存结果；超时以失败结果呈现。

    场景: shell命令值执行
      当 读取配置命令执行边界
      那么 命令带超时执行且缓存

    @transitions
    场景大纲: 命令值解析推进
      假如 命令值解析处于 <from> 且守卫为 <guard>
      当 发生 <event>
      那么 进入 <to>

      例子:
        | from   | event          | to       | guard                    |
        | 未缓存 | 解析 ! 前缀命令 | 已缓存成功 | 命令在 10 秒内成功结束 |
        | 未缓存 | 解析 ! 前缀命令 | 已缓存失败 | 超时                     |
        | 未缓存 | 解析 ! 前缀命令 | 已缓存失败 | 执行失败                 |
        | 已缓存成功 | 再次解析同一命令 | 已缓存成功 | 命中进程内缓存      |
        | 已缓存失败 | 再次解析同一命令 | 已缓存失败 | 命中进程内缓存      |
        | 未缓存 | 解析字面量     | 未缓存   | 不以 ! 为前缀           |
        | 已缓存成功 | 缓存条数达上限 | 未缓存   | 清空后重新写入           |
        | 已缓存失败 | 缓存条数达上限 | 未缓存   | 清空后重新写入           |

  @req:r1825
  规则: provider 走模型端口
    LLM provider 必须实现 XyModel 端口并由装配注入；对话循环不得托管具体厂商实现子树。 由 crate 图与 provider 装配单测覆盖，不单独扩 BDD step。

  @req:r1826
  规则: provider-port-injection
    agent 持有的 model registry 须以 Arc<dyn XyModel> 存储 provider；选择 provider 不得要求 agent 命名具体 provider struct。

    场景: 厂商端口注入
      当 读取模型注册表存储
      那么 以抽象 trait 对象持有
  @req:r1912
  规则: provider-config-value-expression
    provider 注册配置值（models.entries 条目 api_key / model / base_url / api / compat 字段）须支持配置值解析表达式 $VAR、${VAR}、${VAR:-default} 与 !command；纯字面量保持原样；未绑定变量或命令执行失败 须以可读错误拒绝装配（带 alias 与字段上下文）；表达式解析 须与模板渲染（{{ secret.X }} / {{ env.Y }}）共存。

    场景: 厂商配置值表达式边界
      当 读取 provider 注册配置值解析
      那么 展开表达式并兼容字面量

  场景大纲: 配置值解析裁决矩阵
    假如 配置值为 <raw>，变量已绑定为 <bound>，shell 命令结果可读为 <runnable>
    当 解析该配置值
    那么 结果为 <outcome>

    例子:
      | raw              | bound | runnable | outcome          |
      | plain string     | 是    | 是       | 原样字面量       |
      | $HOME            | 是    | 是       | 展开变量值       |
      | ${VAR:-fallback} | 否    | 是       | 采用默认值       |
      | ${NOPE}          | 否    | 是       | 未绑定变量拒绝   |
      | !printf ok       | 是    | 是       | 采用命令输出     |
      | !printf ok       | 是    | 否       | 超时以失败呈现   |
