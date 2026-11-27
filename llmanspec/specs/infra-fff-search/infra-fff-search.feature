# language: zh-CN
# purpose: fff 工具源：默认装配的 ffgrep / fffind，按工作区惰性建索引，插件缺失回落内置检索。

功能: infra-fff-search

  @req:r2979
  规则: fff-tool-surface
    tools-fff 插件 须提供 ffgrep 与 fffind 两个 XyTool。ffgrep 须接受 query（必填）、path、glob、mode（smart / literal / regex / fuzzy）、definitionsOnly、context、limit、timeout；输出 须含相对路径、行号与匹配行。fffind 须接受 query（必填）、path、mode（fuzzy / glob / regex）、limit、timeout；输出 须为相对路径列表。limit 须钳制：ffgrep 1..200，fffind 1..1000；timeout 须遵循全局工具超时语义（正整数秒、钳制 600s、默认 60s）。ffgrep 须声明 replaces grep，fffind 须声明 replaces find。

    场景: ffgrep 内容检索
      假如 会话工作区存在文件 "src/main.rs" 内容为 "fn main() {}"
      当 以 ffgrep 检索 "fn main"
      那么 输出含 "src/main.rs:" 与 "fn main"

    场景: fffind 路径检索
      假如 会话工作区存在文件 "src/lib.rs"
      当 以 fffind 检索 "lib"
      那么 输出含 "src/lib.rs"

    场景: ffgrep 拒绝零超时
      假如 会话工作区存在文件 "src/main.rs"
      当 以 ffgrep 检索 "fn main" 且 timeout 为 0
      那么 ffgrep 以无效 timeout 错误拒绝

  @req:r2980
  规则: fff-index-lifecycle
    索引 须按会话工作区惰性建立并在进程内复用；不得在仓库内写入索引文件。首次扫描 须有上限（默认 10s）；超时 须继续在已索引部分搜索并标注 partial，不得无限阻塞。搜索 须在阻塞线程池执行，不得阻塞 async runtime。不同工作区 须各自持有独立索引，不得串用结果。

    场景: 索引按工作区隔离
      假如 两个会话工作区分别存在不同文件
      当 分别以 ffgrep 检索各自文件
      那么 各自输出只含本工作区路径

    @transitions
    场景大纲: 索引相位推进
      假如 工作区索引处于 <from> 且守卫为 <guard>
      当 发生 <event>
      那么 进入 <to>

      例子:
        | from   | event        | to       | guard                    |
        | 未建   | 首次检索     | 已建全量 | 扫描在超时内就绪         |
        | 未建   | 首次检索     | 已建部分 | 扫描超时                 |
        | 已建全量 | 再次检索   | 已建全量 | 命中同工作区缓存         |
        | 已建部分 | 再次检索   | 已建部分 | 命中同工作区缓存         |
        | 已建部分 | 后台扫描完成 | 已建全量 | 剩余文件已扫描           |
        | 已建全量 | 另一工作区检索 | 未建   | 新工作区无缓存           |

  @req:r2981
  规则: fff-fallback
    tools-fff 未装配或 feature fff 关闭时，内置 grep / find 须保持可用；不得因 fff 缺失使工具集为空或启动失败。fff 索引初始化失败时 工具 须返回可读错误，不得静默改用内置语义。

    场景: 插件缺失回落内置
      假如 tools-fff 插件未装配
      当 装配工具集
      那么 含 grep 与 find 且不含 ffgrep

  @req:r3350
  规则: fff-cancel-all-modes
    检索取消 须 在 fuzzy / glob / regex 全部分支生效；索引仍 partial 时 输出 须 附后台扫描仍在进行的信号。由单测覆盖。

  场景大纲: 索引就绪判定矩阵
    假如 索引缓存状态为 <cache>，扫描在超时内就绪为 <ready>，feature fff 启用为 <feature>
    当 执行 ffgrep 检索
    那么 结果为 <outcome>

    例子:
      | cache   | ready | feature | outcome        |
      | 未命中  | 是    | 是      | 新建索引且全量 |
      | 未命中  | 否    | 是      | 新建索引且标注 partial |
      | 命中    | 是    | 是      | 复用索引且全量 |
      | 命中    | 否    | 是      | 复用索引且标注 partial |
      | 未命中  | 是    | 否      | 回落内置 grep  |
