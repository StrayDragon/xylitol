// ~keep
// Web 端轻量 Mermaid ASCII 降级渲染：无宿主 merman 时把常见 flow 边链转为可读图，无法识别则返回 null 走源码降级。

function cleanNode(raw: string): string {
  const value = raw.trim().replace(/^"|"$/g, "");
  const match =
    /^([A-Za-z0-9_\u4e00-\u9fa5-]+)\s*(\(\(.*\)\)|\[.*\]|\(.*\)|\{.*\})$/.exec(
      value,
    );
  if (!match) return value;
  const label = match[2].trim();
  if (label.startsWith("[[") && label.endsWith("]]")) return label;
  return label;
}

function arrowOf(operator: string): string {
  if (operator.includes("-.->")) return "┄┄▶";
  if (operator.includes("==>")) return "══▶";
  if (operator.includes("---")) return "───";
  return "──▶";
}

export function renderMermaidAscii(
  source: string,
  width: number,
): string[] | null {
  if (width <= 0) return null;
  const lines: string[] = [];
  for (const rawLine of source.replace(/\r\n/g, "\n").split("\n")) {
    const line = rawLine.trim();
    if (!line || line.startsWith("%%") || line.startsWith("flowchart") || line.startsWith("graph")) {
      continue;
    }
    if (
      line.startsWith("subgraph") ||
      line === "end" ||
      line.startsWith("direction ") ||
      line.startsWith("classDef") ||
      line.startsWith("class ") ||
      line.startsWith("style ") ||
      line.startsWith("click ") ||
      line.startsWith("linkStyle")
    ) {
      continue;
    }
    for (const statement of line.split(";")) {
      const trimmed = statement.trim().replace(/;$/, "");
      if (!trimmed) continue;
      const segments = trimmed.split(/\s*(--+>|==+>|-\.->|---)\s*/);
      if (segments.length < 3) continue;
      const nodes: string[] = [];
      const arrows: string[] = [];
      let pendingLabel = "";
      for (let index = 0; index < segments.length; index += 1) {
        const segment = segments[index];
        if (index % 2 === 1) {
          arrows.push(arrowOf(segment));
          continue;
        }
        let body = segment.trim();
        const labelMatch = /^\|([^|]+)\|\s*(.*)$/.exec(body);
        if (labelMatch) {
          pendingLabel = labelMatch[1].trim();
          body = labelMatch[2].trim();
        }
        if (body) {
          if (nodes.length > 0 && pendingLabel) {
            arrows[arrows.length - 1] = `${arrows[arrows.length - 1].slice(0, -1)}${pendingLabel}──▶`;
          }
          nodes.push(cleanNode(body));
          pendingLabel = "";
        }
      }
      if (nodes.length < 2 || arrows.length === 0) continue;
      let rendered = nodes[0];
      for (let index = 1; index < nodes.length; index += 1) {
        const arrow = arrows[Math.min(index - 1, arrows.length - 1)] ?? "──▶";
        rendered += ` ${arrow} ${nodes[index]}`;
      }
      while (rendered.length > width && width > 4) {
        lines.push(rendered.slice(0, width));
        rendered = rendered.slice(width);
      }
      lines.push(rendered);
    }
  }
  return lines.length > 0 ? lines : null;
}
