//! Mermaid 渲染边界：TUI 输出 merman Unicode/CJK 文本图，Web/GUI 输出可缩放 SVG。

use serde::Serialize;

/// 单次 Mermaid 渲染允许的源码字节上限。
pub const MERMAID_MAX_SOURCE_BYTES: usize = 32_768;

/// 一次 Mermaid 渲染结果；任一视图不可用时为 `None`，由前端回退源码。
#[derive(Debug, Clone, Default, Serialize)]
pub struct MermaidRender {
    pub lines: Option<Vec<String>>,
    pub svg: Option<String>,
}

/// 渲染 Mermaid；非法源码或超宽返回空结构，由调用方决定回退源码。
pub fn render_mermaid(source: &str, width: usize) -> Result<MermaidRender, String> {
    if source.len() > MERMAID_MAX_SOURCE_BYTES {
        return Err(format!("source exceeds {MERMAID_MAX_SOURCE_BYTES} bytes"));
    }
    if width == 0 {
        return Ok(MermaidRender::default());
    }
    Ok(MermaidRender {
        lines: render_ascii(source, width),
        svg: render_svg(source),
    })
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
}
