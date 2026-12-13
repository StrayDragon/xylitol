# language: zh-CN
# purpose: 剪贴板集成 — 原生剪贴板、OSC 52 与图片复制支持；图片处理含格式检测、缩放、方向校正与多模态载荷装配。

功能: infra-clipboard

  @req:r13
  规则: 文本复制
    System 须提供 copy_to_clipboard(text)，经平台原生工具将 UTF-8 文本复制到系统剪贴板。
    场景: 拖选选择复制助手正文
      假如 ApplicationOwned 应用会话已 begin 且 transcript 有可拖选文本
      当 未修饰左键拖选非空范围并松开
      那么 发出 OSC52 剪贴板序列

  @req:r14
  规则: 平台回退顺序
    System 须按顺序尝试平台原生剪贴板：native addon > pbcopy/clip > wl-copy > xclip/xsel > termux-clipboard-set > OSC 52。
    场景: 缺省模式行内
      假如 新建默认 TUI
      当 查询交互模式
      那么 模式为 Inline 且应用会话未激活

  @req:r15
  规则: 剪贴板图片读取
    System 须在支持平台上读取剪贴板图片数据并检测 MIME 类型。
    场景: 复制提示可观察
      假如 ApplicationOwned 应用会话已 begin 且 transcript 有可拖选文本
      当 松手复制成功
      那么 copy-notice 信号可观察且空选不发

  @req:r16
  规则: OSC52远端降级
    原生剪贴板不可用时，System 须对远程会话（SSH）回退到 OSC 52 转义序列。
    场景: OSC52远端回退
      假如 ApplicationOwned 应用会话已 begin 且 transcript 有可拖选文本
      当 未修饰左键拖选非空范围并松开
      那么 发出 OSC52 剪贴板序列

  @req:r17
  规则: OSC52载荷上限
    System 须遵守 OSC 52 载荷大小限制（编码后 100KB），超出时 须跳过 OSC 52 回退。
    场景: 空选区静默
      假如 ApplicationOwned 应用会话已 begin 且 transcript 有可拖选文本
      当 松手复制成功
      那么 copy-notice 信号可观察且空选不发

  @req:r18
  规则: 剪贴板错误上报
    所有剪贴板方法均失败时，System 须返回描述性错误，不得静默吞掉失败。
    场景: 编辑器复制路径仅
      假如 ApplicationOwned 下 Editor 有多行缓冲
      当 在 Editor 内未修饰拖选跨行并松开
      那么 仅输入缓冲文本进入复制路径且 transcript 选区未写入

  @req:r19
  规则: 图片临时文件落盘
    System 须提供将剪贴板图片字节写入 tempfile 的能力：文件名含不可预测分量；扩展名由 MIME 推导；返回绝对路径。不得写入固定世界可读路径（如 ~/.xylitol/paste.png）。写盘失败 须返回描述性错误。
    场景: 图片粘贴来自Host
      当 以主机泵注入剪贴板图片后按粘贴键
      那么 编辑器插入落盘路径文本且路径经 Driver 暂存

  @req:r20
  规则: 剪贴板文本读取
    剪贴板回退无独立转移函数
    System 须提供 read_clipboard_text：在支持平台上读取系统剪贴板 UTF-8 文本；无文本时返回空/None；工具不可用或失败 须返回描述性错误。不得依赖 OSC 52 读取（OSC 52 仅用于写出回退）。

    场景: 文本读取经Host泵
      当 以主机泵完成一轮含已提交 assistant 的对话后提交 "/history-copy-last"
      那么 剪贴板收到 assistant 正文且未复制 thinking

  @req:r1440
  规则: 图片受约束缩放
    System 须提供 resize_image()，将图片缩放到可配置 max width/height/bytes 内并保持宽高比。

    场景: 受约束图片缩放
      当 以限幅选项缩放内存图片
      那么 输出 base64 且宽高与字节受限
  @req:r1441
  规则: EXIF方向校正
    System 须加载图片时应用 EXIF orientation 元数据并相应校正像素数据。

    场景: EXIF方向边界
      当 读取图像解码方向边界
      那么 解码应用 EXIF 定向且像素校正在册
  @req:r1442
  规则: 图片格式转换
    System 须支持常见图片格式（PNG、JPEG、WebP）互转，需要缩小时自动选择 JPEG 与可配置 quality。

    场景: 超限图片格式转换
      当 请求将超限图片转为受限格式
      那么 输出采用压缩格式编码
  @req:r1443
  规则: 多模态载荷装配
    System 须产出适合 multimodal LLM 输入的输出：base64 编码 JPEG/PNG，载荷低于 4.5MB，含原始尺寸元数据。

    场景: 多模态载荷边界
      当 从图片文件产出多模态载荷
      那么 base64 载荷在带宽上限内且含媒体类型
  @req:r1444
  规则: 路径装配图片部件
    载荷装配以 @req 场景「路径至图片部件」为可执行真源
    System 须提供从本地图片路径产出 multimodal ImageContent（或等价 AgentPart::Image）的入口：读取文件、经图像缩放约束尺寸与载荷、填充 media_type 与 base64 data。路径不可读或超限失败 须返回描述性错误，不得静默跳过。

    场景: 路径至图片部件
      当 从本地图片路径装配图片构件
      那么 得到多模态图片构件
