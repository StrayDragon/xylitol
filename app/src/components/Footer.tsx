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
      <Text testID="footer-online" class="ml-2 text-xs text-muted-foreground">
        {`在线 ${props.store.presences().length}`}
      </Text>
      <If when={props.store.isReadOnly()}>
        {() => (
          <Text testID="viewer-badge" class="ml-2 rounded bg-muted px-1 text-xs text-muted-foreground">
            只读围观
          </Text>
        )}
      </If>
    </View>
  );
}
