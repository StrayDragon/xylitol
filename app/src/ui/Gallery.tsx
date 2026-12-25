// ~keep
// UI Foundation 榜样画廊页：供 nsh test --target tui 与人工视觉巡检验证基础控件、异常回调隔离与右上角 Toast 避让。

import { mount, signal, Text, View } from "nsh";
import { Input } from "nsh/base";
import type { ToastItem } from "../store";
import { Badge, Button, FacetSurface, ToastOverlay } from "./index";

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
