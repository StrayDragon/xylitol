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
