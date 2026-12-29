// ~keep
// 声明式 SurfaceCard：6 种固定原语实证映射（TextView/Table/RadioGroup/Checkbox/Input onBlur/KV 对齐行）与轨道 2 富视图按需入口。

import { effect, platform, signal, Text, View } from "nsh";
import {
  Button,
  Checkbox,
  DataTable,
  FacetSurface,
  Icon,
  Input,
  Link,
  MarkdownView,
  Radio,
  RadioGroup,
  safeAsyncHandler,
} from "../ui";
import { FRAME_TICKET_TTL_MS, type FrameTicketRecord } from "../store";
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
  richTicket: (surfaceId: string) => `surface-rich-ticket-${surfaceId}`,
  richLink: (surfaceId: string) => `surface-rich-link-${surfaceId}`,
  richUrl: (surfaceId: string) => `surface-rich-url-${surfaceId}`,
  richExpiry: (surfaceId: string) => `surface-rich-expiry-${surfaceId}`,
  richRefresh: (surfaceId: string) => `surface-rich-refresh-${surfaceId}`,
  block: (surfaceId: string, index: number) => `surface-block-${surfaceId}-${index}`,
  unknownBlock: (surfaceId: string, index: number) =>
    `surface-unknown-block-${surfaceId}-${index}`,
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
) => void | Promise<SurfacePayload | null | void>;

export interface SurfaceCardProps {
  payload: SurfacePayload;
  readOnly: boolean;
  onPatch: PatchHandler;
  onAction: (surface: SurfacePayload, action: SurfaceAction) => void;
  onOpenRich?: (surface: SurfacePayload) => void;
  onRequestFrameTicket?: (surfaceId: string) => void | Promise<FrameTicketRecord | null>;
  frameTicket?: FrameTicketRecord | null;
}

const KNOWN_BLOCK_TYPES = new Set([
  "markdown",
  "kv",
  "checklist",
  "select",
  "input",
  "table",
]);

function blockTypeOf(block: SurfaceBlock): string {
  const raw = (block as { type?: unknown }).type;
  return typeof raw === "string" ? raw : "unknown";
}

function hasRichView(payload: SurfacePayload): boolean {
  return payload.html !== null && payload.html !== undefined || payload.kind === "mcp_app";
}

export function SurfaceCard(props: SurfaceCardProps) {
  const hasRich = () => hasRichView(props.payload);
  const blocks = () => props.payload.blocks ?? [];
  const inputCommits = new Map<
    string,
    (revisionOverride?: number) => Promise<SurfacePayload | null | void> | void
  >();
  const flushInputs = async (): Promise<SurfacePayload | null> => {
    let latest: SurfacePayload | null = null;
    for (const commit of inputCommits.values()) {
      const updated = await commit(latest?.revision);
      if (updated) latest = updated;
    }
    return latest;
  };
  const runAction = safeAsyncHandler(async (action: SurfaceAction) => {
    const latest = await flushInputs();
    props.onAction(latest ?? props.payload, action);
  });
  const actionVariant = (
    style: string | null | undefined,
  ): "primary" | "secondary" | "danger" | "ghost" => {
    if (style === "primary") return "primary";
    if (style === "secondary") return "secondary";
    if (style === "danger") return "danger";
    return "ghost";
  };

  return (
    <FacetSurface
      testID={SURFACE_CARD_IDS.card(props.payload.surface_id)}
      tone="primary"
      elevation="focus"
      class="gap-2"
    >
      <View class="flex-row items-center gap-2">
        <Icon name="surface" tone="primary" size="xs" />
        <Text testID={SURFACE_CARD_IDS.title} class="select-none text-sm font-semibold text-foreground">
          {props.payload.title ?? props.payload.kind}
        </Text>
        <If when={props.readOnly}>
          {() => (
            <Text
              testID={SURFACE_CARD_IDS.viewerBadge(props.payload.surface_id)}
              class="select-none text-xs text-muted-foreground"
            >
              只读围观
            </Text>
          )}
        </If>
        <Text
          testID={SURFACE_CARD_IDS.revision(props.payload.surface_id)}
          class="select-none text-xs text-muted-foreground"
        >
          {`rev ${props.payload.revision ?? 0}`}
        </Text>
      </View>
      <Each of={blocks()} key="index">
        {(block, index) => (
          <BlockView
            block={block()}
            index={index()}
            surfaceId={props.payload.surface_id}
            revision={props.payload.revision ?? 0}
            readOnly={props.readOnly}
            onPatch={props.onPatch}
            registerInputCommit={(blockId, commit) => {
              inputCommits.set(blockId, commit);
            }}
            unregisterInputCommit={(blockId) => {
              inputCommits.delete(blockId);
            }}
          />
        )}
      </Each>
      <If when={blocks().length === 0 && !hasRich()}>
        {() => (
          <Text testID={SURFACE_CARD_IDS.fallback} class="select-none text-xs text-muted-foreground">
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
                  variant={actionVariant(action().style)}
                  onPress={() => runAction(action())}
                />
              )}
            </Each>
          </View>
        )}
      </If>
      <If when={hasRich()}>
        {() => (
          <RichSurface
            payload={props.payload}
            readOnly={props.readOnly}
            onOpenRich={props.onOpenRich}
            onRequestFrameTicket={props.onRequestFrameTicket}
            frameTicket={props.frameTicket ?? null}
          />
        )}
      </If>
    </FacetSurface>
  );
}

function RichSurface(props: {
  payload: SurfacePayload;
  readOnly: boolean;
  onOpenRich?: (surface: SurfacePayload) => void;
  onRequestFrameTicket?: (surfaceId: string) => void | Promise<FrameTicketRecord | null>;
  frameTicket: FrameTicketRecord | null;
}) {
  const isTerminal = platform.idiom === "terminal";
  const clock = signal(Date.now());
  const ttlSeconds = Math.round(FRAME_TICKET_TTL_MS / 1000);

  // ~keep 到期后由计时器推进本地时钟，令 TTL 提示无需用户操作也能切换为过期态。
  effect(() => {
    const record = props.frameTicket;
    if (!record) return;
    const now = Date.now();
    clock.set(now);
    const remaining = record.expiresAtMs - now;
    if (remaining <= 0) return;
    const handle = setTimeout(() => {
      clock.set(Date.now());
    }, remaining + 10);
    return () => clearTimeout(handle);
  });

  const ticketValid = () => {
    const record = props.frameTicket;
    return record !== null && clock() < record.expiresAtMs;
  };
  const ticketExpired = () => {
    const record = props.frameTicket;
    return record !== null && clock() >= record.expiresAtMs;
  };
  const requestTicket = safeAsyncHandler(() => {
    return props.onRequestFrameTicket?.(props.payload.surface_id);
  });

  return (
    <View
      testID={SURFACE_CARD_IDS.rich(props.payload.surface_id)}
      class="gap-1 rounded-(--radius) bg-surface-code px-2 py-1"
    >
      <Text
        testID={SURFACE_CARD_IDS.richFallbackNotice(props.payload.surface_id)}
        class="text-xs text-muted-foreground"
      >
        {isTerminal ? "富视图已降级为状态文本与结构化操作" : "包含交互富视图，可按需打开"}
      </Text>
      <Text
        testID={SURFACE_CARD_IDS.stateText(props.payload.surface_id)}
        class="select-text text-xs text-foreground"
      >
        {props.payload.state_text || props.payload.fallback_text}
      </Text>
      <If when={!isTerminal}>
        {() => (
          <Button
            testID={SURFACE_CARD_IDS.richOpen(props.payload.surface_id)}
            label="打开富视图"
            variant="primary"
            onPress={() => props.onOpenRich?.(props.payload)}
          />
        )}
      </If>
      <If when={isTerminal}>
        {() => (
          <View class="gap-1">
            <If when={ticketValid()}>
              {() => (
                <View class="gap-0.5">
                  <Link
                    testID={SURFACE_CARD_IDS.richLink(props.payload.surface_id)}
                    href={props.frameTicket?.url ?? ""}
                    title={props.payload.title ?? props.payload.kind}
                  >
                    <Text class="select-none text-xs text-primary underline">
                      在浏览器打开
                    </Text>
                  </Link>
                  <Text
                    testID={SURFACE_CARD_IDS.richUrl(props.payload.surface_id)}
                    class="select-text text-xs text-muted-foreground"
                  >
                    {props.frameTicket?.url ?? ""}
                  </Text>
                </View>
              )}
            </If>
            <If when={!ticketValid() && !ticketExpired()}>
              {() => (
                <Button
                  testID={SURFACE_CARD_IDS.richTicket(props.payload.surface_id)}
                  label="在浏览器打开"
                  variant="secondary"
                  onPress={requestTicket}
                />
              )}
            </If>
            <If when={ticketExpired()}>
              {() => (
                <Text
                  testID={SURFACE_CARD_IDS.richExpiry(props.payload.surface_id)}
                  class="text-xs text-warning"
                >
                  {`链接已过期（单次有效 ${ttlSeconds}s），请刷新链接`}
                </Text>
              )}
            </If>
            <If when={ticketValid()}>
              {() => (
                <Text
                  testID={SURFACE_CARD_IDS.richExpiry(props.payload.surface_id)}
                  class="text-xs text-muted-foreground"
                >
                  {`单次有效 ${ttlSeconds}s，不支持超链接终端可直接复制上方纯文本 URL`}
                </Text>
              )}
            </If>
            <If when={ticketValid() || ticketExpired()}>
              {() => (
                <Button
                  testID={SURFACE_CARD_IDS.richRefresh(props.payload.surface_id)}
                  label="刷新链接"
                  variant="secondary"
                  onPress={requestTicket}
                />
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
  registerInputCommit?: (
    blockId: string,
    commit: (revisionOverride?: number) => Promise<SurfacePayload | null | void> | void,
  ) => void;
  unregisterInputCommit?: (blockId: string) => void;
}) {
  const draft = signal(props.block.type === "input" ? props.block.value : "");
  let lastCommittedValue = props.block.type === "input" ? props.block.value : "";
  effect(() => {
    if (props.block.type !== "input") return;
    const next = props.block.value;
    // ~keep 仅未脏的输入跟随服务端新值；用户尚未提交的草稿不被同卡刷新静默覆盖。
    if (draft() === lastCommittedValue) {
      draft.set(next);
      lastCommittedValue = next;
    } else if (next === draft()) {
      lastCommittedValue = next;
    }
  });

  const commitInput = (
    value: string,
    revisionOverride?: number,
  ): Promise<SurfacePayload | null | void> | void => {
    if (props.block.type !== "input") return;
    if (props.readOnly) return;
    if (value === lastCommittedValue) return;
    lastCommittedValue = value;
    return props.onPatch(
      props.surfaceId,
      { type: "set_input", block_id: props.block.id, value },
      revisionOverride ?? props.revision,
    );
  };

  effect(() => {
    if (props.block.type !== "input" || !props.registerInputCommit) return;
    const blockId = props.block.id;
    props.registerInputCommit(blockId, (revisionOverride) =>
      commitInput(draft(), revisionOverride),
    );
    return () => props.unregisterInputCommit?.(blockId);
  });

  const isKnown = () => KNOWN_BLOCK_TYPES.has(blockTypeOf(props.block));

  return (
    <View class="gap-1">
      <View testID={SURFACE_CARD_IDS.block(props.surfaceId, props.index)} class="gap-1">
        <If when={props.block.type === "markdown"}>
          {() => (
            <MarkdownView
              markdown={props.block.type === "markdown" ? props.block.text : ""}
              class="text-xs text-foreground"
            />
          )}
        </If>
        <If when={props.block.type === "kv"}>
          {() => (
            <View class="gap-0.5">
              <Each
                of={props.block.type === "kv" ? props.block.items : []}
                key={(item) => item[0]}
              >
                {(item) => (
                  <View class="flex-row items-start gap-2">
                    <Text class="w-24 shrink-0 text-xs text-muted-foreground">
                      {item()[0]}
                    </Text>
                    <Text class="flex-1 select-text text-xs text-foreground">
                      {item()[1]}
                    </Text>
                  </View>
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
              <RadioGroup
                axis="vertical"
                accessibilityLabel={
                  props.block.type === "select" ? props.block.label : "选项"
                }
              >
                <Each
                  of={props.block.type === "select" ? props.block.options : []}
                  key={(option) => option.value}
                >
                  {(option) => (
                    <Radio
                      testID={SURFACE_CARD_IDS.select(
                        props.surfaceId,
                        props.block.type === "select" ? props.block.id : "",
                        option().value,
                      )}
                      label={option().label}
                      checked={
                        props.block.type === "select"
                          ? props.block.selected === option().value
                          : false
                      }
                      disabled={props.readOnly}
                      onCheckedChange={(checked) => {
                        if (!checked) return;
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
                    />
                  )}
                </Each>
              </RadioGroup>
            </View>
          )}
        </If>
        <If when={props.block.type === "input"}>
          {() => (
            <View class="gap-1">
              <Text class="select-none text-xs text-muted-foreground">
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
                  props.block.type === "input" ? (props.block.placeholder ?? "") : ""
                }
                readonly={props.readOnly}
                submitBehavior="submit"
                onChange={({ value }) => draft.set(value)}
                onSubmit={({ text }) => commitInput(text)}
                onBlur={() => commitInput(draft())}
              />
            </View>
          )}
        </If>
        <If when={props.block.type === "table"}>
          {() => (
            <DataTable
              accessibilityLabel="表格"
              headers={props.block.type === "table" ? props.block.headers : []}
              rows={props.block.type === "table" ? props.block.rows : []}
            />
          )}
        </If>
      </View>
      <If when={!isKnown()}>
        {() => (
          <View
            testID={SURFACE_CARD_IDS.unknownBlock(props.surfaceId, props.index)}
            class="gap-0.5 rounded-(--radius) bg-surface-code px-2 py-1"
          >
            <Text class="text-xs text-muted-foreground">
              {`未知块类型：${blockTypeOf(props.block)}（已安全降级）`}
            </Text>
          </View>
        )}
      </If>
    </View>
  );
}
