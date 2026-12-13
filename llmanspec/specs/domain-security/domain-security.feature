# language: zh-CN
# purpose: 安全策略 — 含工具级门控的 permission 系统、trust store 与审批工作流。

功能: domain-security

  @req:r35
  规则: Security 包装器
    SecurityToolWrapper 须包装 XyTool（非 adk_core::Tool），并在工具执行前强制审批策略。

    场景: Xy工具审批
      假如 需审批的工具被 SecurityToolWrapper 包装
      当 调用工具
      那么 审批检查在 XyTool::execute 前运行且拒绝时阻止
  @req:r44
  规则: 仅收紧
    System 须仅允许三层配置覆盖收紧规则，不得放宽。

    场景: 禁止模式块覆盖
      假如 user 配置试图允许禁止 pattern
      当 合并配置
      那么 禁止 pattern 仍被阻止
  @req:r50
  规则: 统一 path 字段检查
    SecurityEngine 须在评估文件系统工具访问时同时检查 'file_path' 与 'path' 参数字段。

    场景: 路径字段绕过
      假如 安全启用且 forbidden_patterns=['/etc/**']
      当 grep 以 path='/etc/passwd' 调用
      那么 SecurityEngine 返回 Blocked
  @req:r53
  规则: MCP 工具安全策略
    SecurityEngine 须对 MCP 工具（名称前缀 'mcp__'（及过渡期遗留 'mcp-' / 'mcp_' / 'mcp:'））应用专用策略分支，含显式 server/tool 允许列表与默认拒绝语义。

    场景: MCP缺省拒绝
      假如 安全启用且无 MCP 允许列表
      当 agent 调用 mcp_server_tool
      那么 SecurityEngine 返回 Blocked 并附理由
  @req:r56
  规则: 安全默认启用
    生产构建中 SecurityConfig.enabled 须默认为 true。

    场景: 缺省启用
      假如 全新安装无配置覆盖
      当 SecurityEngine 初始化
      那么 enabled 字段为 true
  @req:r59
  规则: hook 超时杀进程
    Hook 执行器 须在超时时杀死子进程，并 须支持可配置 fail-open 或 fail-closed 行为。

    场景: 钩子杀死时超时
      假如 hook 配置 timeout=100ms
      当 hook 脚本运行 sleep 999
      那么 子进程被杀且动作为 Block（默认 fail-closed）
  @req:r61
  规则: 网络域强制
    SecurityEngine 须对 bash/curl 与 MCP SSE URL 强制 network.allowed_domains 与 network.blocked_domains。该行为 须有可执行 BDD 场景（live domain-security.feature / network-domain-block）。

    场景: 网络领域块
      假如 沙箱引擎已初始化
      当 检查网络域名 "evil.com"
      那么 结果应为拒绝且原因含 denied_domains
  @req:r64
  规则: Permission 配置结构
    System 须定义 PermissionConfig 结构，含 enabled、backend（PermissionBackend，当前仅 Glob）、filesystem（read_allowed、write_allowed、write_denied）、network（allowed_domains、denied_domains）、process（allowed_paths），可从 config.yaml security.permission 键加载。

    场景: 权限配置
      假如 config.yaml 含 security.permission.filesystem.write_denied=['.env']
      当 加载安全配置
      那么 write_denied 字段含 .env 且配置键来自 security.permission 非 security.sandbox
  @req:r65
  规则: 文件系统权限检查
    文件系统工具（read、write、edit）须在执行前检查 XyPermission。路径匹配 write_denied 或（read_allowed 非空时）不匹配 read_allowed 时，工具 须返回 access-denied 错误。

    场景: 拒绝写入
      假如 沙箱引擎已初始化
      当 检查写入路径 "/project/.env"
      那么 结果应为拒绝且原因含 write_denied

    场景: 允许写入
      假如 沙箱引擎已初始化
      当 检查写入路径 "/project/src/main.rs"
      那么 结果应为允许

    场景大纲: 文件系统权限裁决矩阵
      假如 权限配置 enabled 为 <enabled>，write_denied 命中为 <denied>，write_allowed 非空为 <write_list>，read_allowed 非空为 <read_list>
      当 以 <op> 检查路径
      那么 裁决为 <verdict>

      例子:
        | enabled | op    | denied | write_list | read_list | verdict   |
        | 否      | write | 是     | 是         | 是        | Allow     |
        | 是      | write | 是     | 否         | 否        | Deny      |
        | 是      | write | 否     | 是         | 否        | Deny      |
        | 是      | write | 否     | 否         | 否        | Allow     |
        | 是      | read  | 否     | 否         | 是        | Deny      |
        | 是      | read  | 否     | 否         | 否        | Allow     |

  @req:r66
  规则: 网络权限检查
    Bash 执行 须对命令文本中出现的 URL 检查 XyPermission 的 network.allowed_domains 与 network.denied_domains。域被拒绝或（allowed_domains 非空时）不在允许列表时，执行 须被阻止。

    场景: bash网址网络门禁
      当 读取网络权限裁决
      那么 域名按 allow/deny 列表裁决并默认拒绝
  @req:r1423
  规则: Permission trait
    System 须提供 protocol::XyPermission trait（自 XySandboxEngine 重命名），含 check_read(path)、check_write(path)、check_network(domain)、check_process(path)，返回 XyPermissionVerdict（自 XySandboxVerdict 重命名）。该 trait 为 ReAct 循环在工具分发前消费的进程内建议性 permission 门控，非安全边界。具体后端（禁用时 AllowAllPermission、配置模式匹配 GlobPolicy）位于 infra/。

    场景: 权限trait
      假如 permission 后端实例已构造
      当 调用 check_read("/tmp/test")
      那么 返回 XyPermissionVerdict 且默认后端为 AllowAllPermission
  @req:r1424
  规则: Permission 默认拒绝未列出
    permission.filesystem.read_allowed 非空时，任何不匹配允许 pattern 的路径 须视为拒绝（默认拒绝）。permission.network.allowed_domains 非空时，任何不匹配允许 pattern 的域 须视为拒绝。

    场景: 缺省拒绝读取
      假如 permission.filesystem.read_allowed=['/home/user/project']
      当 read 工具读取 /etc/passwd
      那么 permission engine 返回 access-denied
  @req:r71
  规则: 信任单一事实来源
    项目 trust 状态 须在 infra 层 trust 模块有单一真源；agent 层 不得含自有 trust store 或 trust resolver。

    场景: 信任单一来源真源
      当 扫描信任存储真源
      那么 项目 trust 状态在 infra 单点维护
  @req:r72
  规则: 信任持久化格式
    Trust 决策 须持久化为 JSON 文件，映射规范绝对目录路径到布尔 trust 决策（true=trusted、false=untrusted）或 null（已清除）。store 须支持父目录继承：祖先目录上的 trust 决策适用于全部后代项目目录，除非被覆盖。

    场景: 父继承
      假如 trust store 将 /home/user 设为 true
      当 查询 is_trusted('/home/user/projects/foo')
      那么 经父继承返回 true

    场景: 子项覆盖
      假如 trust store 将 /home/user 设为 true 且 /home/user/evil 设为 false
      当 查询 is_trusted('/home/user/evil')
      那么 返回 false（最近祖先胜出）
  @req:r73
  规则: 信任解析管线
    信任解析以 @req 场景「覆盖胜出」「无输入自动信任」等为可执行真源
    项目 trust 解析 须遵循固定优先级：(1) 显式 CLI 覆盖（--trust / --no-trust）；(2) 无 trust 所需输入时自动 trust；(3) 带父继承的持久 store 查找；(4) 配置默认策略（always / never / ask）；(5) 仅 has_ui 为 true 时 app UI 提示；(6) 回退 deny。解析 须同时返回决策与原因。

    场景: 覆盖胜出
      假如 trust store 将项目标为 untrusted
      当 以 trust_override=Some(true) 调用解析
      那么 结果为 trusted 且原因为 Override

    场景: 无输入自动信任
      假如 目录无 .xylitol/ 且无 .agents/skills/
      当 无覆盖调用解析
      那么 结果为 trusted 且原因为 NoTrustInputs

    场景: 回退拒绝无界面
      假如 目录有 trust 所需输入、无存储决策、默认策略 Ask 且 has_ui=false
      当 调用解析
      那么 结果非 trusted 且原因为 FallbackNoUi

    @flow
    场景大纲: 信任解析优先级推进

      例子:
        | 当前步骤 | 分支 | 下一步 | 条件 |
        | 解析入口 | 应用显式 CLI 覆盖 | 覆盖裁决 | 显式 CLI 覆盖 |
        | 解析入口 | 检查 trust 所需输入 | 自动信任 | 无 trust 所需输入 |
        | 解析入口 | 查找持久 store | 存储裁决 | 持久 store 命中 |
        | 解析入口 | 判定默认策略 | UI 提示 | has_ui 为 true |
        | UI 提示 | 用户确认 | 提示裁决 | 用户确认 |
        | UI 提示 | 回退 deny | 回退裁决 | 回退 |
  @req:r74
  规则: 信任 UI 回调注入
    trust resolver 须接受 app 步骤的 on_prompt 回调，不得直接做终端 I/O。app/ 层负责提供提示回调；agent/ 与 infra/ 层对 trust 决策 须保持 UI 无关。

    场景: 回调被调用
      假如 解析在 has_ui=true 时到达 Ask 步骤
      当 用户回调选择 Trust 选项
      那么 决策为 trusted 且原因为 UserPrompt，选择持久化到 store
  @req:r75
  规则: 信任状态接线
    agent 启动时，项目 CWD 的已解析 trust 决策 须应用于门控项目范围 settings 与资源。项目未 trusted 时 SettingsManager 须拒绝加载项目范围 settings。SettingsManager 上独立 project_trusted bool 切换 须由已解析 trust 决策替换（per t1 单一真源）。

    场景: 未信任块项目设置
      假如 项目有 .xylitol/settings.json 且项目解析为未 trusted
      当 SettingsManager 加载 settings
      那么 项目范围 settings 不合并到有效 settings
  @req:r76
  规则: 信任命令接线
    信任相关产品命令（如 /trust）须经 Driver/composition（或等价应用缝）调用 TrustManager/端口持久化决策；不得从应用面 reach-in infra::trust 具体类型。会话中运行信任命令 须为当前项目 CWD 持久化决策；写盘成功后本会话 不得自动重载项目 skills/MCP/context（用户显式 /reload 或重启除外）。

    场景: 命令持久化
      假如 项目 CWD 中有活动会话
      当 用户经产品命令面运行信任命令
      那么 经应用缝持久化到 trust store，后续解析返回持久化值，且本会话不自动重载项目资源
  @req:r1425
  规则: Permission 非安全边界
    文档与命名 须明示 XyPermission 为建议性：礼貌阻止循环调用被拒绝工具，但不阻止主机级访问，因 bash 仍可删文件且恶意 prompt 不受 containment。真实隔离 须来自 OS、容器或 VM 边界（如未来将工具执行委托到沙箱的工具路由模式）；扩展 XyPermission 不得被视为增加安全控制。

    场景: 权限建议仅
      当 读取权限边界文档
      那么 明示建议性且不阻塞主机级访问

  @req:r3002
  规则: 工具子进程凭据剥离
    Host 租约凭据不得出现在模型执行的工具子进程继承环境中；bash、检索/进程工具、交互 bash、外部插件、hooks 与 MCP stdio 子进程须在 spawn 前移除保留凭据环境变量（`XYLITOL_SERVE_TOKEN` / `XYLITOL_AUTH_TOKEN`）。凭据只经 0600 文件与注册契约传递。

    场景: 工具子进程无凭据环境
      假如 进程环境含 XYLITOL_SERVE_TOKEN
      当 构建 bash 工具子进程环境
      那么 该变量被移除

  @req:r3216
  规则: trust-store-hardening
    trust store 须以 0600 权限原子写入，lock 文件 0600；store 须含 schema version 与 HMAC-SHA256 完整性字段，密钥存于 agent dir（0600）；旧格式或宽权限文件 须迁移；HMAC 不匹配或密钥缺失 须按未决处理并记篡改审计，不得静默信任。

    场景: trust存储私有权限
      假如 trust store 首次写入
      当 检查文件权限与格式
      那么 store/key 均为 0600 且 store 含 version 与 hmac

    场景: trust篡改拒绝
      假如 trust store 条目被改写但 hmac 未更新
      当 查询项目 trust
      那么 返回未决且审计含 trust_tamper
  @req:r3217
  规则: trust-audit-log
    trust 决策 须写 JSONL 审计（agent dir 下 audit/trust.log，0600），事件含 trust_grant / trust_deny / trust_revoke / trust_tamper / trust_recheck / trust_store_write，字段含 ts / event / actor / session_id / workspace / decision / source / hmac_ok / reason；轮转默认 10 MiB × 5、保留 90 天且可配置；trust.audit 默认 true；审计写失败 不得改变决策。

    场景: trust审计事件
      假如 用户在 TUI 授予项目 trust
      当 写入 trust store
      那么 审计含 trust_grant 且 actor=tui、source=tui_prompt
  @req:r3218
  规则: 信任仅作建议
    trust store 是 advisory，不是安全边界；文档 须明示同用户进程可改 store / key / audit，真隔离依赖 OS sandbox / 独立用户 / 容器；不得把 HMAC 描述为防同用户攻击。

    # 说明: 文档性规则（advisory 边界），无法程序化表达；保留裸规则并在此记录理由。
  @req:r3219
  规则: 信任决策仅人类
    trust 决策 只允许人类操作（CLI/TUI 交互或 host unary 已认证 client）；不得注册为 LLM 可调用工具。

    @decision_table
    场景大纲: trust 人类唯一

      例子:
        | 操作来源 | 结论 |
        | CLI/TUI 交互 | 允许 |
        | host unary 已认证 client | 允许 |
        | LLM 工具 | 拒绝 |
        | * | 拒绝 |
  @req:r3220
  规则: trust-resume-recheck
    resume / 物化 writer 时 须按 workspace 重新解析 trust 并记 trust_recheck；不得直接复用启动缓存作为唯一来源。

    场景: resume重校验
      假如 session resume 到已存 trust 决策的 workspace
      当 host 物化 writer
      那么 审计含 trust_recheck 且 source=resume

  @req:r3243
  规则: mcp-token-store
    MCP token 须存于 agent 目录下 0600 文件；写入须原子替换；Debug 输出须脱敏；token 不得进 config / secret.env / 日志 / 工具子进程 env。由单测覆盖，不扩 BDD step。

  @req:r3258
  规则: codemode-exec-permission
    run_code 须映射 check_process(workspace)；嵌套调用须逐次走权限；凭据不得进入 guest；文档须明示 permission 非安全边界。由单测覆盖，不扩 BDD step。

  @req:r3316
  规则: 项目注入器信任门禁
    context_inject 的 project 层 必须 随 trust 门禁：未信任项目 不得 加载其注入器配置。

  @req:r3344
  规则: file-lock-raii
    文件锁 须 以 RAII guard 持有（Drop 删锁文件）；持锁路径 panic 不得 留下死锁文件；获取 须 指数退避重试。由单测覆盖。

  @req:r3345
  规则: 陈旧锁回收
    锁文件 mtime 超阈值（默认 30s）须 视为陈旧并回收后重试；锁内容 须 记 pid 辅助诊断。由单测覆盖。
