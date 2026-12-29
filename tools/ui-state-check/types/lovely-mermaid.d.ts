// ~keep
// lovely-mermaid 终端文本图类型声明模板：由 build-vendor.ts 同步输出至 app/src/vendor/lovely-mermaid/index.d.ts。

export type Role = "border" | "text" | "edge" | "edgeLabel" | "title" | "none";

export interface Span {
  text: string;
  role: Role;
  classes?: string[];
  href?: string;
}

export interface MermaidArt {
  plain: string[];
  styled: Span[][];
  width: number;
  classDefs: Record<string, Record<string, string>>;
  warnings: string[];
}

export type DiagramKind =
  | "flowchart"
  | "state"
  | "class"
  | "er"
  | "sequence"
  | "pie"
  | "mindmap"
  | "timeline"
  | "gitgraph";

export declare function render(src: string): MermaidArt | null;
export declare function diagramKind(src: string): DiagramKind | null;
export declare function sourceBox(src: string, maxWidth?: number): MermaidArt;
