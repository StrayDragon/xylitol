// ~keep
// 只读 UI 扩展注册表：为 nsh/extensions 与 rutis 预留自定义 Surface 渲染器、命令与 Dock 挂件槽位。

export type DockSlot = "left" | "right";

export interface SurfaceRendererExtension {
  readonly id: string;
  readonly surfaceKind: string;
  readonly title?: string;
  readonly component?: string;
}

export interface ToolRendererExtension {
  readonly id: string;
  readonly wireName: string;
  readonly title?: string;
  readonly component?: string;
}

export interface CommandExtension {
  readonly id: string;
  readonly name: string;
  readonly description?: string;
  readonly aliases?: readonly string[];
}

export interface DockWidgetExtension {
  readonly id: string;
  readonly title: string;
  readonly slot?: DockSlot | "both";
  readonly component?: string;
}

export interface UiExtensionManifest {
  readonly id: string;
  readonly name: string;
  readonly version: string;
  readonly surfaceRenderers?: readonly SurfaceRendererExtension[];
  readonly toolRenderers?: readonly ToolRendererExtension[];
  readonly commands?: readonly CommandExtension[];
  readonly dockWidgets?: readonly DockWidgetExtension[];
}

export interface UiExtensionRegistry {
  readonly extensions: readonly UiExtensionManifest[];
  surfaceRenderer(surfaceKind: string): SurfaceRendererExtension | null;
  toolRenderer(wireName: string): ToolRendererExtension | null;
  commands(): readonly CommandExtension[];
  dockWidgets(slot?: DockSlot): readonly DockWidgetExtension[];
  extension(extensionId: string): UiExtensionManifest | null;
}

function freezeManifest(manifest: UiExtensionManifest): UiExtensionManifest {
  return Object.freeze({
    ...manifest,
    surfaceRenderers: Object.freeze((manifest.surfaceRenderers ?? []).map((item) => Object.freeze({ ...item }))),
    toolRenderers: Object.freeze((manifest.toolRenderers ?? []).map((item) => Object.freeze({ ...item }))),
    commands: Object.freeze((manifest.commands ?? []).map((item) => Object.freeze({ ...item }))),
    dockWidgets: Object.freeze((manifest.dockWidgets ?? []).map((item) => Object.freeze({ ...item }))),
  });
}

export function createUiExtensionRegistry(
  manifests: readonly UiExtensionManifest[] = [],
): UiExtensionRegistry {
  const extensions = Object.freeze(manifests.map(freezeManifest));
  const renderers = new Map<string, SurfaceRendererExtension>();
  const toolRenderers = new Map<string, ToolRendererExtension>();
  const commands: CommandExtension[] = [];
  const dockWidgets: DockWidgetExtension[] = [];

  for (const manifest of extensions) {
    for (const renderer of manifest.surfaceRenderers ?? []) {
      if (!renderers.has(renderer.surfaceKind)) renderers.set(renderer.surfaceKind, renderer);
    }
    for (const toolRenderer of manifest.toolRenderers ?? []) {
      if (!toolRenderers.has(toolRenderer.wireName)) {
        toolRenderers.set(toolRenderer.wireName, toolRenderer);
      }
    }
    for (const command of manifest.commands ?? []) commands.push(command);
    for (const widget of manifest.dockWidgets ?? []) dockWidgets.push(widget);
  }

  const frozenRenderers = new Map(
    Array.from(renderers.entries()).map(([kind, renderer]) => [kind, renderer] as const),
  );
  const frozenToolRenderers = new Map(
    Array.from(toolRenderers.entries()).map(([wireName, renderer]) => [wireName, renderer] as const),
  );
  const frozenCommands = Object.freeze(commands.slice());
  const frozenDockWidgets = Object.freeze(dockWidgets.slice());

  return Object.freeze({
    extensions,
    surfaceRenderer(surfaceKind: string): SurfaceRendererExtension | null {
      return frozenRenderers.get(surfaceKind) ?? null;
    },
    toolRenderer(wireName: string): ToolRendererExtension | null {
      return frozenToolRenderers.get(wireName) ?? null;
    },
    commands(): readonly CommandExtension[] {
      return frozenCommands;
    },
    dockWidgets(slot?: DockSlot): readonly DockWidgetExtension[] {
      if (!slot) return frozenDockWidgets;
      return frozenDockWidgets.filter(
        (widget) => widget.slot === undefined || widget.slot === "both" || widget.slot === slot,
      );
    },
    extension(extensionId: string): UiExtensionManifest | null {
      return extensions.find((manifest) => manifest.id === extensionId) ?? null;
    },
  });
}

export const createExtensionRegistry = createUiExtensionRegistry;

export const uiExtensionRegistry: UiExtensionRegistry = createUiExtensionRegistry();

export const UI_EXTENSION_REGISTRY = uiExtensionRegistry;

export type ToolRendererKind =
  | "readOnly"
  | "edit"
  | "write"
  | "exec"
  | "codeMode"
  | "surface"
  | "mcp"
  | "skill"
  | "extension"
  | "fallback";

export interface BuiltinToolRenderer {
  readonly id: string;
  readonly wireName: string;
  readonly kind: Exclude<ToolRendererKind, "extension" | "mcp" | "skill" | "fallback">;
  readonly title: string;
}

export const BUILTIN_TOOL_RENDERERS: Readonly<Record<string, BuiltinToolRenderer>> = Object.freeze({
  read: Object.freeze({ id: "tool.read", wireName: "read", kind: "readOnly", title: "read" }),
  glob: Object.freeze({ id: "tool.glob", wireName: "glob", kind: "readOnly", title: "glob" }),
  grep: Object.freeze({ id: "tool.grep", wireName: "grep", kind: "readOnly", title: "grep" }),
  edit: Object.freeze({ id: "tool.edit", wireName: "edit", kind: "edit", title: "edit" }),
  edit_guided: Object.freeze({
    id: "tool.edit_guided",
    wireName: "edit_guided",
    kind: "edit",
    title: "edit",
  }),
  write: Object.freeze({ id: "tool.write", wireName: "write", kind: "write", title: "write" }),
  bash: Object.freeze({ id: "tool.bash", wireName: "bash", kind: "exec", title: "bash" }),
  shell: Object.freeze({ id: "tool.shell", wireName: "shell", kind: "exec", title: "shell" }),
  run_code: Object.freeze({
    id: "tool.run_code",
    wireName: "run_code",
    kind: "codeMode",
    title: "run_code",
  }),
  surface: Object.freeze({
    id: "tool.surface",
    wireName: "surface",
    kind: "surface",
    title: "surface",
  }),
});

// ~keep 内置工具渲染分发的只读别名，Feature Views 统一经 resolveToolRenderer 消费。
export const toolRenderers = BUILTIN_TOOL_RENDERERS;

export interface ToolRendererDispatch {
  readonly source: "extension" | "builtin" | "fallback";
  readonly wireName: string;
  readonly kind: ToolRendererKind;
  readonly title: string;
  readonly component?: string;
}

export function builtinToolRenderer(wireName: string): BuiltinToolRenderer | null {
  return BUILTIN_TOOL_RENDERERS[wireName] ?? null;
}

export function resolveToolRenderer(
  wireName: string,
  registry: UiExtensionRegistry = uiExtensionRegistry,
): ToolRendererDispatch {
  const extension = registry.toolRenderer(wireName);
  if (extension) {
    return {
      source: "extension",
      wireName,
      kind: "extension",
      title: extension.title ?? wireName,
      component: extension.component,
    };
  }
  if (wireName.startsWith("mcp:")) {
    return { source: "builtin", wireName, kind: "mcp", title: wireName };
  }
  if (wireName.startsWith("$") || wireName.startsWith("skill:")) {
    return { source: "builtin", wireName, kind: "skill", title: wireName };
  }
  const builtin = BUILTIN_TOOL_RENDERERS[wireName];
  if (builtin) {
    return { source: "builtin", wireName, kind: builtin.kind, title: builtin.title };
  }
  return { source: "fallback", wireName, kind: "fallback", title: wireName || "tool" };
}
