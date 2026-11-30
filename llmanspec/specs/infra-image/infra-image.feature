# language: zh-CN
# purpose: 图片处理：格式检测、缩放、方向校正与终端渲染。
功能: infra-image

  @req:r1440
  规则: image-resize
    System 须提供 resize_image()，将图片缩放到可配置 max width/height/bytes 内并保持宽高比。

    场景: 受约束图片缩放
      当 以限幅选项缩放内存图片
      那么 输出 base64 且宽高与字节受限
  @req:r1441
  规则: exif-orientation
    System 须加载图片时应用 EXIF orientation 元数据并相应校正像素数据。

    场景: EXIF方向边界
      当 读取图像解码方向边界
      那么 解码应用 EXIF 定向且像素校正在册
  @req:r1442
  规则: format-convert
    System 须支持常见图片格式（PNG、JPEG、WebP）互转，需要缩小时自动选择 JPEG 与可配置 quality。

    场景: 超限图片格式转换
      当 请求将超限图片转为受限格式
      那么 输出采用压缩格式编码
  @req:r1443
  规则: multi-modal-prep
    System 须产出适合 multimodal LLM 输入的输出：base64 编码 JPEG/PNG，载荷低于 4.5MB，含原始尺寸元数据。

    场景: 多模态载荷边界
      当 从图片文件产出多模态载荷
      那么 base64 载荷在带宽上限内且含媒体类型
  @req:r1444
  规则: path-to-multimodal-image
    载荷装配以 @req 场景「路径至图片部件」为可执行真源；本图只示推进方向。
    System 须提供从本地图片路径产出 multimodal ImageContent（或等价 AgentPart::Image）的入口：读取文件、经图像缩放约束尺寸与载荷、填充 media_type 与 base64 data。路径不可读或超限失败 须返回描述性错误，不得静默跳过。

    场景: 路径至图片部件
      当 从本地图片路径装配图片构件
      那么 得到多模态图片构件

  @flow
  场景大纲: 图片载荷装配推进

    例子:
      | 当前步骤 | 分支 | 下一步 | 元信息 |
      | 未读取 | 读取文件 | 已读取 | source=本地图片 |
      | 已读取 | 应用EXIF方向 | 方向已校正 | source=本地图片 |
      | 方向已校正 | 按上限缩放 | 尺寸已受限 | source=本地图片 |
      | 尺寸已受限 | 检查字节上限 | 载荷已合格 | source=本地图片 |
      | 载荷已合格 | 编码base64 | 载荷已编码 | source=本地图片 |
      | 载荷已编码 | 填充媒体类型 | 部件已装配 | source=本地图片 |
      | 未读取 | 读取文件失败 | 读取已失败 | source=不可读路径 |
      | 尺寸已受限 | 超限转压缩格式 | 已转压缩格式 | source=超限图片 |
      | 读取已失败 | 重新装配 | 未读取 | source=本地图片 |
      | 已转压缩格式 | 重新装配 | 未读取 | source=本地图片 |
      | 部件已装配 | 重新装配 | 未读取 | source=本地图片 |
