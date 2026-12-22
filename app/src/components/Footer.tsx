// ~keep
// 底部 1 行常驻 Footer：[[Workstream]] 状态、MCP 计数与 Meter 摘要。
// 高度钉成 16 点（= 终端一个 Cell），保证 TUI 下永远只占一行。

import { Text, View } from "nsh";
import { footerLine, type MockHarness } from "../mock";

export function Footer(props: { harness: MockHarness }) {
  return (
    <View
      testID="footer"
      class="flex-row items-center border-t border-border"
      style={{ height: 16, paddingHorizontal: 8 }}
    >
      <Text testID="footer-summary" class="text-xs text-muted-foreground" style={{ numberOfLines: 1 }}>
        {footerLine(props.harness)}
      </Text>
    </View>
  );
}
