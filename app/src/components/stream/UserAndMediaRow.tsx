// ~keep
// C2a 用户消息原子行：时间戳、插队轻标、>10 行粘贴折叠、4 模态附件芯片与 32x32 缩略图 Dialog 灯箱。

import { computed, effect, Image, keymap, platform, Text, View, windowSize } from "nsh";
import type { AppStore, TranscriptItem } from "../../store";
import {
  Badge,
  Button,
  CollapsibleRow,
  Dialog,
  Icon,
  LAYOUT,
  safeHandler,
} from "../../ui";
import { StreamBand } from "./StreamBand";
import {
  attachmentSrc,
  formatBytes,
  formatClockTime,
  lineCount,
  modalityOf,
  MODALITY_LABEL,
  shortHash,
} from "./helpers";
import { STREAM_IDS } from "./ids";

export function UserAndMediaRow(props: { store: AppStore; item: () => TranscriptItem }) {
  const text = computed(() => props.item().text ?? "");
  const lines = computed(() => lineCount(text()));
  const isLongPaste = computed(() => lines() > 10);
  const pasteKey = computed(() => `paste:${props.item().id}`);
  const pasteOpen = computed(() => props.store.isItemExpanded(pasteKey()));
  const attachments = computed(() => props.item().attachments ?? []);
  const isSteer = computed(() => Boolean(props.item().isSteer));
  const createdAt = computed(() => formatClockTime(props.item().createdAtMs));
  const source = computed(() => props.item().source ?? "");
  const isExternalSource = computed(
    () =>
      source().length > 0 &&
      !["", "ui", "tui", "web", "cli", "mock", "test"].includes(source()),
  );
  // ~keep 与 StreamBand 分端内边距一致：TUI 单格网格不叠加竖直留白，GUI 与普通步骤色带左右对齐。
  const rowPadding = platform.idiom === "terminal" ? "px-1" : "px-3 py-2";

  return (
    // ~keep 用户消息统一落在 surface-variant（card）色带；外部注入来源叠加 skill 竖条；图标、内容与时间同一行。
    <StreamBand
      testID={STREAM_IDS.userRow(props.item().id)}
      surface="variant"
      padded={false}
      striped={isExternalSource()}
      tone="skill"
    >
      <View class={`flex-row items-start gap-1.5 ${rowPadding}`}>
        <Icon
          name={isExternalSource() ? "skill" : "prompt"}
          tone={isExternalSource() ? "skill" : "primary"}
          size="xs"
        />
        <View class="min-w-0 flex-1 gap-1.5">
          <View class="flex-row items-start justify-between gap-2">
            <View class="min-w-0 flex-1 flex-row flex-wrap items-start gap-1.5">
              <If when={isSteer()}>
                {() => (
                  <Badge
                    testID={STREAM_IDS.steerBadge(props.item().id)}
                    label="插队"
                    tone="warning"
                    subtle
                  />
                )}
              </If>
              <If when={isExternalSource()}>
                {() => (
                  <Text class="select-none text-xs text-skill">{`${source()} · 外部注入`}</Text>
                )}
              </If>
              <If when={isLongPaste()}>
                {() => (
                  <View class="min-w-0 flex-1">
                    <CollapsibleRow
                      testID={STREAM_IDS.pasteCollapse(props.item().id)}
                      triggerTestID={STREAM_IDS.pasteTrigger(props.item().id)}
                      open={pasteOpen()}
                      title="已折叠粘贴文本"
                      meta={`· ${lines()} 行`}
                      accessibilityLabel="长粘贴内容"
                      onToggle={() => props.store.toggleItemExpanded(pasteKey())}
                    >
                      <Text
                        testID={STREAM_IDS.pasteBody(props.item().id)}
                        class="select-text text-xs text-foreground"
                      >
                        {text()}
                      </Text>
                    </CollapsibleRow>
                  </View>
                )}
              </If>
              <If when={!isLongPaste()}>
                {() => (
                  <Text
                    testID={STREAM_IDS.userText(props.item().id)}
                    class="min-w-0 flex-1 select-text text-sm text-foreground"
                  >
                    {text()}
                  </Text>
                )}
              </If>
            </View>
            <If when={createdAt().length > 0}>
              {() => (
                <Text
                  testID={STREAM_IDS.userTimestamp(props.item().id)}
                  class="shrink-0 select-none text-xs text-muted-foreground"
                >
                  {createdAt()}
                </Text>
              )}
            </If>
          </View>

          <If when={attachments().length > 0}>
            {() => (
              <View
                testID={STREAM_IDS.userAttachments(props.item().id)}
                class="flex-row flex-wrap items-center gap-2"
              >
                <Each of={attachments()} key={(attachment) => attachment.blake3}>
                  {(attachment, index) => {
                    const modality = () => modalityOf(attachment().content_type);
                    const label = () => `${MODALITY_LABEL[modality()]} · ${formatBytes(attachment().byte_len)}`;
                    const chipLabel = () =>
                      `${MODALITY_LABEL[modality()]} ${shortHash(attachment().blake3)}`;
                    const open = () =>
                      props.store.openLightbox(
                        `${props.item().id}#${index()}`,
                        attachmentSrc(attachment()),
                        `${MODALITY_LABEL[modality()]} ${shortHash(attachment().blake3)}`,
                      );
                    return (
                      <View>
                        <If when={modality() === "image"}>
                          {() => (
                            <Button
                              testID={STREAM_IDS.attachmentThumb(props.item().id, index())}
                              label={`查看大图 ${chipLabel()}`}
                              variant="ghost"
                              class="flex-row items-center gap-2 px-2 py-1"
                              onPress={open}
                            >
                              <View class="flex-row items-center gap-2">
                                <Image
                                  testID={STREAM_IDS.attachmentImage(props.item().id, index())}
                                  src={attachmentSrc(attachment())}
                                  accessibilityLabel={chipLabel()}
                                  style={{
                                    width: LAYOUT.imageThumbPt,
                                    height: LAYOUT.imageThumbPt,
                                    objectFit: "cover",
                                  }}
                                />
                                <View class="gap-0">
                                  <Text class="select-none text-xs font-semibold text-primary">
                                    {`@ ${shortHash(attachment().blake3)}`}
                                  </Text>
                                  <Text class="select-none text-xs text-muted-foreground">
                                    {`${label()} · 查看大图`}
                                  </Text>
                                </View>
                              </View>
                            </Button>
                          )}
                        </If>
                        <If when={modality() !== "image"}>
                          {() => (
                            <View
                              testID={STREAM_IDS.attachmentChip(props.item().id, index())}
                              class="flex-row items-center gap-1 rounded-(--radius) bg-surface-code px-2 py-1"
                            >
                              <Icon name="file" tone="primary" size="xs" />
                              <Text class="select-none text-xs font-semibold text-foreground">
                                {MODALITY_LABEL[modality()]}
                              </Text>
                              <Text class="select-none text-xs text-muted-foreground">
                                {formatBytes(attachment().byte_len)}
                              </Text>
                            </View>
                          )}
                        </If>
                      </View>
                    );
                  }}
                </Each>
              </View>
            )}
          </If>
        </View>
      </View>
    </StreamBand>
  );
}

// ~keep 单例图像灯箱挂载在 Transcript 外层（不在虚拟化 List 行内重复挂载），避免行回收卸载或重复 testID。
export function ImageLightboxDialog(props: { store: AppStore }) {
  const lightbox = computed(() => props.store.lightbox());
  const lightboxOpen = computed(() => Boolean(lightbox()));

  // ~keep 灯箱打开时以组件级 Esc 绑定优先关闭自身，避免与底层 Composer 的取消运行同键双触发。
  effect(() => {
    if (!lightboxOpen()) return;
    return keymap.bind(
      "escape",
      safeHandler(() => props.store.closeLightbox()),
      { when: "always", overFocused: true },
    );
  });

  return (
    <Dialog
      testID={STREAM_IDS.lightbox}
      open={lightboxOpen()}
      title={
        lightbox()?.label ? `图像预览 · ${lightbox()?.label}` : "图像预览"
      }
      closeOnEscape={false}
      onOpenChange={(event) => {
        if (!event.open) props.store.closeLightbox();
      }}
    >
      <If when={lightboxOpen()}>
        {() => {
          const current = () => props.store.lightbox();
          const zoom = () => current()?.zoom ?? 1;
          return (
            <View testID={STREAM_IDS.imageLightbox} class="gap-2">
              <View class="flex-row items-center gap-2">
                <Button
                  testID={STREAM_IDS.lightboxZoomOut}
                  label="-"
                  variant="secondary"
                  onPress={() => props.store.zoomLightbox(-0.25)}
                />
                <Text testID={STREAM_IDS.lightboxZoomValue} class="select-none text-xs text-foreground">
                  {`${Math.round(zoom() * 100)}%`}
                </Text>
                <Button
                  testID={STREAM_IDS.lightboxZoomIn}
                  label="+"
                  variant="secondary"
                  onPress={() => props.store.zoomLightbox(0.25)}
                />
                <Button
                  testID={STREAM_IDS.lightboxZoomReset}
                  label="1:1"
                  variant="secondary"
                  onPress={() => props.store.setLightboxZoom(1)}
                />
              </View>
              <View class="items-center justify-center bg-surface-code p-2">
                <Image
                  testID={STREAM_IDS.lightboxImage}
                  src={current()?.src ?? ""}
                  accessibilityLabel={current()?.label ?? "图像预览"}
                  style={{
                    width: Math.round(160 * zoom()),
                    height: Math.round(120 * zoom()),
                  }}
                />
              </View>
              <View class="flex-row items-center justify-between gap-2">
                <Text class="select-none text-xs text-muted-foreground">
                  {current()?.label ?? ""}
                </Text>
                <Button
                  label="关闭"
                  variant="secondary"
                  size="sm"
                  onPress={() => props.store.closeLightbox()}
                />
              </View>
            </View>
          );
        }}
      </If>
    </Dialog>
  );
}
