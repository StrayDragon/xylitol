// ~keep
// 受控差异视图：统一 classic 指示符，并按主栏可用列数内建 split/unified 分流，避免终端/窄栏出现不可读的并排差异。

import type { StyleProp, ViewStyle } from "nsh";
import { DiffView as BaseDiffView } from "nsh/base";
import { LAYOUT } from "./tokens";

export interface UiDiffCodeViewProps {
  testID?: string;
  oldValue: string;
  newValue: string;
  language?: string | null;
  layout?: "split" | "unified";
  availableCols?: number;
  contextLines?: number;
  expandAll?: boolean;
  softWrap?: boolean;
  class?: string;
  style?: StyleProp<ViewStyle>;
}

export function diffLayoutForCols(cols: number): "split" | "unified" {
  return cols >= LAYOUT.wideSplitCols ? "split" : "unified";
}

export function DiffCodeView(props: UiDiffCodeViewProps) {
  const layout = () =>
    props.layout ??
    diffLayoutForCols(props.availableCols ?? LAYOUT.wideSplitCols);
  return (
    <BaseDiffView
      testID={props.testID}
      oldValue={props.oldValue}
      newValue={props.newValue}
      language={props.language ?? null}
      layout={layout()}
      indicators="classic"
      contextLines={props.contextLines ?? 3}
      expandAll={props.expandAll}
      softWrap={props.softWrap}
      class={props.class}
      style={props.style}
    />
  );
}
