// ~keep
// UI Foundation 活体榜样画廊：直接消费 theme.json 与 icons.ts，供 nsh run / nsh test 实时检验 6 语义色相带、符号表、异常回调隔离与右上角 Toast 避让。

import { mount, signal, Text, View } from "nsh";
import { Input } from "nsh/base";
import type { ToastItem } from "../store";
import {
  Badge,
  Button,
  FacetSurface,
  ICON_TABLES,
  ToastOverlay,
  type IconName,
  type SemanticTone,
} from "./index";

const GALLERY_TONES: readonly SemanticTone[] = [
  "neutral",
  "primary",
  "success",
  "skill",
  "warning",
  "danger",
];

const GALLERY_ICON_KEYS = Object.keys(ICON_TABLES.unicode) as IconName[];

export function UiGallery() {
  const caught = signal("");
  const draft = signal("");
  const toasts = signal<ToastItem[]>([
    { id: "gallery_1", message: "已复制", variant: "success", created_at_ms: 1 },
  ]);

  return (
    <View class="flex-1 bg-background">
      <View class="flex-1 gap-2 p-2">
        <FacetSurface testID="exemplar-facet" tone="skill">
          <View class="flex-row items-center gap-2">
            <Badge testID="exemplar-badge" label="skill" tone="skill" />
            <Text testID="exemplar-caught" class="text-xs text-muted-foreground">
              {caught() || "ready"}
            </Text>
          </View>
          <Button
            testID="exemplar-btn"
            label="触发动作"
            variant="primary"
            onPress={() => {
              throw new Error("handler-failed");
            }}
            onError={(msg) => caught.set(msg)}
          />
        </FacetSurface>
        <View testID="gallery-tones" class="flex-row flex-wrap gap-1">
          <Each of={GALLERY_TONES} key={(tone) => tone}>
            {(tone) => <Badge label={tone()} tone={tone()} subtle />}
          </Each>
        </View>
        <View testID="gallery-icons" class="flex-row flex-wrap gap-1">
          <Each of={GALLERY_ICON_KEYS} key={(key) => key}>
            {(key) => (
              <Text class="text-xs text-foreground">
                {`${ICON_TABLES.unicode[key()]} ${key()}`}
              </Text>
            )}
          </Each>
        </View>
      </View>
      <View class="px-2 py-1">
        <Text testID="draft-echo" class="text-xs text-muted-foreground">
          {draft()}
        </Text>
        <Input
          testID="bottom-input"
          value={draft()}
          placeholder="type"
          autoFocus
          onChange={({ value }) => draft.set(value)}
        />
      </View>
      <ToastOverlay toasts={toasts} topTabsVisible={() => false} />
    </View>
  );
}

mount(UiGallery);
