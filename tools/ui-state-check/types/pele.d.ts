// ~keep
// pele 核心 SVG 渲染器类型声明模板：由 build-vendor.ts 同步输出至 app/src/vendor/pele/index.d.ts。

export interface RenderOptions {
  measurer?: unknown;
  fontFamily?: string;
  fontFamilyMono?: string;
  monospace?: readonly ("members" | "attributes" | "files" | "messages")[];
  fontSize?: number;
  idPrefix?: string;
  responsive?: boolean;
  maxWidth?: number;
  autoDirection?: boolean;
  directionBreakpoint?: number;
  padding?: number;
  limit?: number;
  outputLimit?: number;
  maxEdges?: number;
  linkSchemes?: string[];
  imageSchemes?: string[];
  links?: boolean;
  images?: boolean;
  linkRel?: string;
  icons?: (name: string) => string | null | undefined;
  math?: (tex: string, size: number) => unknown;
  config?: Record<string, unknown>;
  now?: number | Date;
}

export interface RenderResult {
  svg: string;
  width: number;
  height: number;
  links: { id: string; href: string; internal: boolean }[];
  type: string;
  mermaidType: string;
}

export interface Diagram<Model = unknown> {
  type: string;
  parse(
    source: string,
    config: Record<string, unknown>,
    title: string | undefined,
    lineOffset: number,
    limits: { maxEdges: number },
  ): Model;
  render(
    model: Model,
    config: Record<string, unknown>,
    options: RenderOptions,
  ): { svg: string; width: number; height: number; links: { id: string; href: string; internal: boolean }[] };
}

export declare class PeleError extends Error {
  readonly code: string;
}

export declare function register(...list: Diagram<any>[]): void;
export declare function supports(text: string): boolean;
export declare function detectType(text: string): string | null;
export declare function parse(text: string, options?: unknown): Record<string, unknown>;
export declare function render(source: string, options?: RenderOptions): RenderResult;
