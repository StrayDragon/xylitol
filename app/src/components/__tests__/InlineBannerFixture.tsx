// ~keep
// 测试夹具：同时渲染 5 类持久异常引导条，用于逐类验证标题/图标/引导动作与可复制 export 引导。

import { mount, View } from "nsh";
import { InlineBanner } from "../InlineBanner";
import type { InlineBannerInput } from "../../selectors";

const CASES: ReadonlyArray<{ key: string; input: InlineBannerInput }> = [
  {
    key: "missing_api_key",
    input: {
      threadStatus: "idle",
      connectionState: "connected",
      missingApiKey: true,
    },
  },
  {
    key: "host_disconnected",
    input: {
      threadStatus: "idle",
      connectionState: "disconnected",
      missingApiKey: false,
    },
  },
  {
    key: "rate_limited",
    input: {
      threadStatus: "running",
      connectionState: "connected",
      missingApiKey: false,
      rateLimitMessage: "将在 8s 后自动退避重试",
    },
  },
  {
    key: "budget_exhausted",
    input: {
      threadStatus: "budget_exhausted",
      connectionState: "connected",
      missingApiKey: false,
    },
  },
  {
    key: "needs_recovery",
    input: {
      threadStatus: "needs_recovery",
      connectionState: "connected",
      missingApiKey: false,
    },
  },
];

export const INLINE_BANNER_FIXTURE_IDS = {
  root: "inline-banner-fixture",
} as const;

export function InlineBannerFixture() {
  return (
    <View testID={INLINE_BANNER_FIXTURE_IDS.root} class="flex-1 gap-2 bg-background p-2">
      <Each of={CASES} key={(item) => item.key}>
        {(item) => (
          <InlineBanner
            input={item().input}
            exportGuide="export ANTHROPIC_API_KEY=..."
          />
        )}
      </Each>
    </View>
  );
}

mount(InlineBannerFixture);
