// ~keep
// 底部 1 行常驻 Footer：[[Thread]] 状态、MCP 计数与 ResourceMeter 摘要；高度钉成 16pt = 终端 1 Cell。

import { Text, View } from "nsh";
import { formatFooterLine, type AppStore } from "../store";

export function Footer(props: { store: AppStore }) {
  return (
    <View
      testID="footer"
      class="flex-row items-center border-t border-border"
      style={{ height: 16, paddingHorizontal: 8 }}
    >
      <Text testID="footer-summary" class="text-xs text-muted-foreground" style={{ numberOfLines: 1 }}>
        {formatFooterLine(props.store)}
      </Text>
    </View>
  );
}
