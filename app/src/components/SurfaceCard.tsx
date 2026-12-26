// ~keep
// 声明式 SurfaceCard：6 种固定原语与 actions；含 html 时兼作 TUI 降级视图与 Web 富视图入口。

import { effect, platform, signal, Text, View } from "nsh";
import { Button, Checkbox, Input } from "../ui";
import type {
  SurfaceAction,
  SurfaceBlock,
  SurfacePatchInput,
  SurfacePayload,
} from "../protocol";

export const SURFACE_CARD_IDS = {
  card: (surfaceId: string) => `surface-card-${surfaceId}`,
  title: "surface-title",
  viewerBadge: (surfaceId: string) => `surface-viewer-badge-${surfaceId}`,
  revision: (surfaceId: string) => `surface-revision-${surfaceId}`,
  fallback: "surface-fallback",
  action: (surfaceId: string, actionId: string) => `surface-action-${surfaceId}-${actionId}`,
  rich: (surfaceId: string) => `surface-rich-${surfaceId}`,
  richFallbackNotice: (surfaceId: string) => `surface-rich-fallback-notice-${surfaceId}`,
  stateText: (surfaceId: string) => `surface-state-text-${surfaceId}`,
  richOpen: (surfaceId: string) => `surface-rich-open-${surfaceId}`,
  block: (surfaceId: string, index: number) => `surface-block-${surfaceId}-${index}`,
  check: (surfaceId: string, blockId: string, itemId: string) =>
    `surface-check-${surfaceId}-${blockId}-${itemId}`,
  select: (surfaceId: string, blockId: string, option: string) =>
    `surface-select-${surfaceId}-${blockId}-${option}`,
  input: (surfaceId: string, blockId: string) => `surface-input-${surfaceId}-${blockId}`,
} as const;

type PatchHandler = (
  surfaceId: string,
  patch: SurfacePatchInput,
  expectedRevision: number,
) => void;

export function SurfaceCard(props: {
  payload: SurfacePayload;
  readOnly: boolean;
  onPatch: PatchHandler;
  onAction: (surface: SurfacePayload, action: SurfaceAction) => void;
  onOpenRich?: (surface: SurfacePayload) => void;
}) {
  return (
    <View
      testID={SURFACE_CARD_IDS.card(props.payload.surface_id)}
      class="gap-2 rounded-md border border-border px-3 py-2"
    >
      <View class="flex-row items-center gap-2">
        <Text testID={SURFACE_CARD_IDS.title} class="text-sm font-semibold text-foreground">
          {props.payload.title ?? props.payload.kind}
        </Text>
        <If when={props.readOnly}>
          {() => (
            <Text
              testID={SURFACE_CARD_IDS.viewerBadge(props.payload.surface_id)}
              class="text-xs text-muted-foreground"
            >
              只读围观
            </Text>
          )}
        </If>
        <Text
          testID={SURFACE_CARD_IDS.revision(props.payload.surface_id)}
          class="text-xs text-muted-foreground"
        >
          {`rev ${props.payload.revision ?? 0}`}
        </Text>
      </View>
      <Each of={props.payload.blocks ?? []} key="index">
        {(block, index) => (
          <BlockView
            block={block()}
            index={index()}
            surfaceId={props.payload.surface_id}
            revision={props.payload.revision ?? 0}
            readOnly={props.readOnly}
            onPatch={props.onPatch}
          />
        )}
      </Each>
      <If
        when={
          (props.payload.blocks ?? []).length === 0 &&
          (props.payload.html === null || props.payload.html === undefined)
        }
      >
        {() => (
          <Text testID={SURFACE_CARD_IDS.fallback} class="text-xs text-muted-foreground">
            {props.payload.fallback_text || props.payload.state_text}
          </Text>
        )}
      </If>
      <If when={(props.payload.actions ?? []).length > 0}>
        {() => (
          <View class="flex-row flex-wrap gap-2">
            <Each of={props.payload.actions ?? []} key={(action) => action.id}>
              {(action) => (
                <Button
                  testID={SURFACE_CARD_IDS.action(props.payload.surface_id, action().id)}
                  label={action().label}
                  disabled={props.readOnly}
                  variant="ghost"
                  class="rounded border border-border px-2 py-1 active:opacity-70"
                  onPress={() => props.onAction(props.payload, action())}
                >
                  <Text class="text-xs text-foreground">{action().label}</Text>
                </Button>
              )}
            </Each>
          </View>
        )}
      </If>
      <If
        when={
          props.payload.html !== null && props.payload.html !== undefined
        }
      >
        {() => (
          <View
            testID={SURFACE_CARD_IDS.rich(props.payload.surface_id)}
            class="gap-1"
          >
            <Text
              testID={SURFACE_CARD_IDS.richFallbackNotice(props.payload.surface_id)}
              class="text-xs text-muted-foreground"
            >
              富视图已降级为状态文本与结构化操作
            </Text>
            <Text
              testID={SURFACE_CARD_IDS.stateText(props.payload.surface_id)}
              class="text-xs text-foreground"
            >
              {props.payload.state_text || props.payload.fallback_text}
            </Text>
            <If when={platform.os === "web"}>
              {() => (
                <Button
                  testID={SURFACE_CARD_IDS.richOpen(props.payload.surface_id)}
                  label="打开富视图"
                  variant="ghost"
                  class="rounded bg-primary px-2 py-1 active:opacity-70"
                  onPress={() => props.onOpenRich?.(props.payload)}
                >
                  <Text class="text-xs text-primary-foreground">打开富视图</Text>
                </Button>
              )}
            </If>
          </View>
        )}
      </If>
    </View>
  );
}

function BlockView(props: {
  block: SurfaceBlock;
  index: number;
  surfaceId: string;
  revision: number;
  readOnly: boolean;
  onPatch: PatchHandler;
}) {
  const draft = signal(props.block.type === "input" ? props.block.value : "");
  effect(() => {
    if (props.block.type === "input") {
      draft.set(props.block.value);
    }
  });
  return (
    <View class="gap-1">
      <If when={props.block.type === "markdown"}>
        {() => (
          <Text
            testID={SURFACE_CARD_IDS.block(props.surfaceId, props.index)}
            class="text-sm text-foreground"
          >
            {props.block.type === "markdown" ? props.block.text : ""}
          </Text>
        )}
      </If>
      <If when={props.block.type === "kv"}>
        {() => (
          <View class="gap-0">
            <Each
              of={props.block.type === "kv" ? props.block.items : []}
              key={(item) => item[0]}
            >
              {(item) => (
                <Text class="text-xs text-foreground">
                  {`${item()[0]}: ${item()[1]}`}
                </Text>
              )}
            </Each>
          </View>
        )}
      </If>
      <If when={props.block.type === "checklist"}>
        {() => (
          <View class="gap-1">
            <Each
              of={props.block.type === "checklist" ? props.block.items : []}
              key={(item) => item.id}
            >
              {(item) => (
                <Checkbox
                  testID={SURFACE_CARD_IDS.check(
                    props.surfaceId,
                    props.block.type === "checklist" ? props.block.id : "",
                    item().id,
                  )}
                  checked={item().checked}
                  disabled={props.readOnly}
                  onCheckedChange={(checked) => {
                    if (props.block.type !== "checklist") return;
                    props.onPatch(
                      props.surfaceId,
                      {
                        type: "toggle_checklist",
                        block_id: props.block.id,
                        item_id: item().id,
                        checked,
                      },
                      props.revision,
                    );
                  }}
                >
                  <Text class="text-xs text-foreground">{item().text}</Text>
                </Checkbox>
              )}
            </Each>
          </View>
        )}
      </If>
      <If when={props.block.type === "select"}>
        {() => (
          <View class="gap-1">
            <Text class="text-xs text-muted-foreground">
              {props.block.type === "select"
                ? `${props.block.label}: ${props.block.selected ?? "未选择"}`
                : ""}
            </Text>
            <View class="flex-row flex-wrap gap-2">
              <Each
                of={props.block.type === "select" ? props.block.options : []}
                key={(option) => option.value}
              >
                {(option) => (
                  <Button
                    testID={SURFACE_CARD_IDS.select(
                      props.surfaceId,
                      props.block.type === "select" ? props.block.id : "",
                      option().value,
                    )}
                    label={option().label}
                    disabled={props.readOnly}
                    variant="ghost"
                    class="rounded border border-border px-2 py-1 active:opacity-70"
                    onPress={() => {
                      if (props.block.type !== "select") return;
                      props.onPatch(
                        props.surfaceId,
                        {
                          type: "set_select",
                          block_id: props.block.id,
                          value: option().value,
                        },
                        props.revision,
                      );
                    }}
                  >
                    <Text class="text-xs text-foreground">{option().label}</Text>
                  </Button>
                )}
              </Each>
            </View>
          </View>
        )}
      </If>
      <If when={props.block.type === "input"}>
        {() => (
          <View class="gap-1">
            <Text class="text-xs text-muted-foreground">
              {props.block.type === "input" ? props.block.label : ""}
            </Text>
            <Input
              testID={SURFACE_CARD_IDS.input(
                props.surfaceId,
                props.block.type === "input" ? props.block.id : "",
              )}
              class="text-sm text-foreground"
              value={draft()}
              placeholder={
                props.block.type === "input"
                  ? (props.block.placeholder ?? "")
                  : ""
              }
              readonly={props.readOnly}
              submitBehavior="submit"
              onChange={({ value }) => draft.set(value)}
              onSubmit={({ text }) => {
                if (props.block.type !== "input") return;
                props.onPatch(
                  props.surfaceId,
                  { type: "set_input", block_id: props.block.id, value: text },
                  props.revision,
                );
              }}
            />
          </View>
        )}
      </If>
      <If when={props.block.type === "table"}>
        {() => (
          <View class="gap-0">
            <If when={props.block.type === "table" && props.block.headers.length > 0}>
              {() => (
                <Text class="text-xs font-semibold text-foreground">
                  {props.block.type === "table"
                    ? props.block.headers.join(" | ")
                    : ""}
                </Text>
              )}
            </If>
            <Each
              of={props.block.type === "table" ? props.block.rows : []}
              key="index"
            >
              {(row) => (
                <Text class="text-xs text-foreground">{row().join(" | ")}</Text>
              )}
            </Each>
          </View>
        )}
      </If>
    </View>
  );
}
