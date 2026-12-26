// ~keep
// S3_Inspect 工作视图壳：按导航状态机单源 inspectTab 切换 3 子视图；/inspect 与 /debug 由命令执行器进入，Esc 由全局键位返回对话。

import { computed, View } from "nsh";
import type { AppStore } from "../../store";
import { CompareView } from "./CompareView";
import { INSPECT_IDS } from "./ids";
import { PayloadViewer } from "./PayloadViewer";
import { TraceAndDiffView } from "./TraceAndDiffView";

export function InspectWorkspace(props: { store: AppStore }) {
  const tab = computed(() => props.store.nav().context.inspectTab);

  return (
    <View testID={INSPECT_IDS.workspace} class="flex-1 min-h-0">
      <If when={tab() === "traceAndDiff"}>
        {() => <TraceAndDiffView store={props.store} />}
      </If>
      <If when={tab() === "payloadViewer"}>
        {() => <PayloadViewer store={props.store} />}
      </If>
      <If when={tab() === "compare"}>
        {() => <CompareView store={props.store} />}
      </If>
    </View>
  );
}
