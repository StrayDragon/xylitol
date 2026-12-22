// ~keep
// 对话流：首条输入退场后承接 Mock 往返。空态自身永不写入这里。

import { Scroll, Text, View } from "nsh";
import type { MockHarness, MockMessage } from "../mock";

const ROLE_LABEL: Record<MockMessage["role"], string> = {
  user: "你",
  assistant: "xylitol",
  system: "系统",
};

export function Transcript(props: { harness: MockHarness }) {
  return (
    <Scroll testID="transcript" class="flex-1">
      <View class="gap-2 px-3 py-2">
        {props.harness.transcript().map((message) => (
          <View class="gap-0">
            <Text class="text-xs text-muted-foreground">{ROLE_LABEL[message.role]}</Text>
            <Text class="text-sm text-foreground">{message.text}</Text>
          </View>
        ))}
      </View>
    </Scroll>
  );
}
