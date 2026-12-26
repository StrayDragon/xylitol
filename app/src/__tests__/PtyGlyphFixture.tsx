// ~keep
// 真实 PTY 字形探针夹具：以 A/B 哨兵夹住 10 个核心 Nerd Font 图标，供外部 PTY 冒烟测量 1 Cell 宽度。

import { mount, Text, View } from "nsh";
import { Icon, type IconName } from "../ui";

export const PTY_GLYPH_FIXTURE_IDS = {
  root: "pty-glyph-fixture",
} as const;

const CORE_ICONS: readonly IconName[] = Object.freeze([
  "brand",
  "check",
  "error",
  "running",
  "file",
  "skill",
  "branch",
  "alert",
  "mcp",
  "prompt",
]);

mount(() => (
  <View testID={PTY_GLYPH_FIXTURE_IDS.root} class="flex-1 bg-background">
    <View class="flex-row">
      <Each of={CORE_ICONS} key={(name) => name}>
        {(name) => (
          <View class="flex-row">
            <Text>A</Text>
            <Icon name={name()} />
            <Text>B</Text>
          </View>
        )}
      </Each>
    </View>
  </View>
));
