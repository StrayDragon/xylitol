//! Mermaid 渲染边界：TUI 输出 merman Unicode/CJK 文本图，Web/GUI 输出可缩放 SVG。

use serde::{Deserialize, Serialize};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::Semaphore;

/// 单次 Mermaid 渲染允许的源码字节上限。
pub const MERMAID_MAX_SOURCE_BYTES: usize = 32_768;

/// Mermaid 终端文本图允许的最大列宽上限，防止病态超大宽度拉爆布局内存。
pub const MERMAID_MAX_WIDTH: usize = 512;

/// 单次异步 Mermaid 渲染超时上限；超时后退化为空结构由前端回退源码。
pub const MERMAID_RENDER_TIMEOUT: Duration = Duration::from_secs(2);

/// Mermaid 输出通道：允许 TUI 仅算文本图、Web/GUI 仅算 SVG，避免双份 CPU 浪费。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MermaidChannel {
    #[default]
    Both,
    Ascii,
    Svg,
}

/// 一次 Mermaid 渲染结果；任一视图不可用时为 `None`，由前端回退源码。
#[derive(Debug, Clone, Default, Serialize)]
pub struct MermaidRender {
    pub lines: Option<Vec<String>>,
    pub svg: Option<String>,
}

fn mermaid_semaphore() -> &'static Arc<Semaphore> {
    static SEMAPHORE: OnceLock<Arc<Semaphore>> = OnceLock::new();
    // ~keep 限制并发 Mermaid 布局任务数，避免多图或连续调宽占满阻塞线程池。
    SEMAPHORE.get_or_init(|| Arc::new(Semaphore::new(4)))
}

/// 渲染 Mermaid（同时产出文本图与 SVG）；非法源码或超宽返回空结构，由调用方决定回退源码。
pub fn render_mermaid(source: &str, width: usize) -> Result<MermaidRender, String> {
    render_mermaid_for(source, width, MermaidChannel::Both)
}

/// 按指定通道同步渲染 Mermaid；超长源码返回错误，`width == 0` 或解析失败返回空结构。
pub fn render_mermaid_for(
    source: &str,
    width: usize,
    channel: MermaidChannel,
) -> Result<MermaidRender, String> {
    if source.len() > MERMAID_MAX_SOURCE_BYTES {
        return Err(format!("source exceeds {MERMAID_MAX_SOURCE_BYTES} bytes"));
    }
    if width == 0 && channel != MermaidChannel::Svg {
        return Ok(MermaidRender::default());
    }
    let clamped_width = width.min(MERMAID_MAX_WIDTH);
    let lines = match channel {
        MermaidChannel::Both | MermaidChannel::Ascii => render_ascii(source, clamped_width),
        MermaidChannel::Svg => None,
    };
    let svg = match channel {
        MermaidChannel::Both | MermaidChannel::Svg => render_svg(source),
        MermaidChannel::Ascii => None,
    };
    Ok(MermaidRender { lines, svg })
}

/// 在独立阻塞线程池中异步执行 Mermaid 渲染，带并发信号量与 2s 超时保护。
pub async fn render_mermaid_async(
    source: String,
    width: usize,
    channel: MermaidChannel,
) -> Result<MermaidRender, String> {
    if source.len() > MERMAID_MAX_SOURCE_BYTES {
        return Err(format!("source exceeds {MERMAID_MAX_SOURCE_BYTES} bytes"));
    }
    if width == 0 && channel != MermaidChannel::Svg {
        return Ok(MermaidRender::default());
    }
    let Ok(Ok(permit)) = tokio::time::timeout(
        MERMAID_RENDER_TIMEOUT,
        Arc::clone(mermaid_semaphore()).acquire_owned(),
    )
    .await
    else {
        return Ok(MermaidRender::default());
    };
    let join = tokio::task::spawn_blocking(move || {
        // ~keep 许可移入阻塞闭包内，确保即使外层超时返回也不会提前放行新任务突破并发上限。
        let _permit = permit;
        render_mermaid_for(&source, width, channel)
    });
    match tokio::time::timeout(MERMAID_RENDER_TIMEOUT, join).await {
        Ok(Ok(result)) => result,
        Ok(Err(_)) | Err(_) => Ok(MermaidRender::default()),
    }
}

fn render_ascii(source: &str, width: usize) -> Option<Vec<String>> {
    // ~keep 渲染边界统一 catch_unwind，异常 Mermaid 不得拖垮终端宿主。
    let rendered = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut options = merman::ascii::AsciiRenderOptions::default();
        options.charset = merman::ascii::AsciiCharset::Unicode;
        options.terminal_width_profile = merman::ascii::TerminalWidthProfile::Cjk;
        options.layout_profile = merman::ascii::AsciiLayoutProfile::Compact;
        options.color_mode = merman::ascii::AsciiColorMode::Plain;

        let viewport = merman::ascii::AsciiViewportPolicy::with_max_width(width)
            .overflow(merman::ascii::AsciiOverflowPolicy::Fallback)
            .trim(merman::ascii::AsciiTrimPolicy::TrimTrailingSpaces);

        let request = merman::AsciiRequest {
            options,
            viewport,
            ..Default::default()
        };
        merman::Renderer::new().render_ascii_with(source, request, merman::OperationControl::new())
    }));
    match rendered {
        Ok(Ok(output)) => {
            let rows: Vec<String> = output.as_text().lines().map(ToOwned::to_owned).collect();
            (!rows.is_empty()).then_some(rows)
        }
        _ => None,
    }
}

fn render_svg(source: &str) -> Option<String> {
    // ~keep Web/GUI 矢量渲染同样在宿主边界隔离 panic，失败时前端回退源码。
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        merman::Renderer::new()
            .render_svg(source)
            .ok()
            .map(|output| output.svg().to_owned())
    }))
    .ok()
    .flatten()
    .filter(|svg| !svg.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_unicode_lines_and_svg_for_cjk_flowchart() {
        let rendered = render_mermaid("flowchart LR\n  A[请求入口] --> B[模型路由]", 80)
            .expect("valid mermaid");
        let lines = rendered.lines.expect("ascii lines");
        let joined = lines.join("\n");
        assert!(joined.contains("请求入口"));
        assert!(joined.contains("模型路由"));
        let svg = rendered.svg.expect("svg output");
        assert!(svg.contains("<svg"));
    }

    #[test]
    fn degrades_invalid_source_and_zero_width() {
        let invalid = render_mermaid("not a diagram", 80).expect("invalid source resolves");
        assert!(invalid.lines.is_none());
        assert!(invalid.svg.is_none());
        let zero =
            render_mermaid("flowchart LR\n  Alpha --> Beta", 0).expect("zero width resolves");
        assert!(zero.lines.is_none());
        assert!(zero.svg.is_none());
    }

    #[test]
    fn rejects_source_over_bound() {
        let source = format!("flowchart LR\n{}", "A --> B\n".repeat(5_000));
        let error = render_mermaid(&source, 80).expect_err("oversized source rejected");
        assert!(error.contains("exceeds"));
    }

    #[tokio::test]
    async fn renders_single_channel_async_without_redundant_work() {
        let ascii =
            render_mermaid_async("flowchart LR\n  A --> B".into(), 80, MermaidChannel::Ascii)
                .await
                .expect("ascii render");
        assert!(ascii.lines.is_some());
        assert!(ascii.svg.is_none());

        let svg = render_mermaid_async("flowchart LR\n  A --> B".into(), 0, MermaidChannel::Svg)
            .await
            .expect("svg render ignores ascii width");
        assert!(svg.lines.is_none());
        assert!(svg.svg.as_deref().is_some_and(|s| s.contains("<svg")));
    }
}
