// ~keep
// C2a 用户消息原子行：时间戳、插队轻标、>10 行粘贴折叠、4 模态附件芯片与 32x32 缩略图 Dialog 灯箱。

import { computed, Image, Text, View } from "nsh";
import type { AppStore, TranscriptItem } from "../../store";
import { Badge, Button, CollapsibleRow, Dialog, Icon, LAYOUT } from "../../ui";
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

  return (
    // ~keep 用户消息整块落在低对比 Surface 色带上；外部注入来源叠加 skill 竖条区分。
    <StreamBand
      testID={STREAM_IDS.userRow(props.item().id)}
      striped={isExternalSource()}
      tone="skill"
    >
      <View class="flex-row items-center gap-1.5">
        <Icon name="prompt" tone="primary" size="xs" />
        <Text class="select-none text-xs font-semibold text-foreground">你</Text>
        <If when={isSteer()}>
          {() => (
            <Badge
              testID={STREAM_IDS.steerBadge(props.item().id)}
              label="插队"
              tone="primary"
              subtle
            />
          )}
        </If>
        <If when={isExternalSource()}>
          {() => (
            <Text class="select-none text-xs text-skill">{`${source()} · 外部注入`}</Text>
          )}
        </If>
        <If when={createdAt().length > 0}>
          {() => (
            <Text
              testID={STREAM_IDS.userTimestamp(props.item().id)}
              class="select-none text-xs text-muted-foreground"
            >
              {createdAt()}
            </Text>
          )}
        </If>
      </View>

      <View class="pl-3">
        <If when={isLongPaste()}>
          {() => (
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
          )}
        </If>
        <If when={!isLongPaste()}>
          {() => (
            <Text
              testID={STREAM_IDS.userText(props.item().id)}
              class="select-text text-sm text-foreground"
            >
              {text()}
            </Text>
          )}
        </If>
      </View>

      <If when={attachments().length > 0}>
        {() => (
          <View
            testID={STREAM_IDS.userAttachments(props.item().id)}
            class="flex-row flex-wrap items-center gap-2 pl-3"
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
                          <Text class="select-none text-xs text-muted-foreground">{label()}</Text>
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
    </StreamBand>
  );
}

// ~keep 单例图像灯箱挂载在 Transcript 外层（不在虚拟化 List 行内重复挂载），避免行回收卸载或重复 testID。
export function ImageLightboxDialog(props: { store: AppStore }) {
  const lightbox = computed(() => props.store.lightbox());
  const lightboxOpen = computed(() => Boolean(lightbox()));

  return (
    <Dialog
      testID={STREAM_IDS.lightbox}
      open={lightboxOpen()}
      title={
        lightbox()?.label ? `图像预览 · ${lightbox()?.label}` : "图像预览"
      }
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
              <Text class="select-none text-xs text-muted-foreground">
                {current()?.label ?? ""}
              </Text>
            </View>
          );
        }}
      </If>
    </Dialog>
  );
}
