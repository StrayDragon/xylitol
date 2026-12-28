// ~keep
// Inspect 子视图就近 testID 常量（禁止裸串与 TS enum）。

import type { InspectTab } from "../../navigation";

export const INSPECT_IDS = {
  workspace: "inspect-workspace",
  view: (tab: InspectTab) => `inspect-view-${tab}`,
  traceFilter: "inspect-trace-filter",
  traceTree: "inspect-trace-tree",
  traceEmpty: "inspect-trace-empty",
  traceDetailEmpty: "inspect-trace-detail-empty",
  traceDetailTitle: "inspect-trace-detail-title",
  traceSummary: "inspect-trace-summary",
  traceDiff: "inspect-trace-diff",
  compactionPanel: "inspect-compaction-panel",
  compactionTrigger: "inspect-compaction-trigger",
  compactionSummary: "inspect-compaction-summary",
  compactionOperations: "inspect-compaction-operations",
  compactionGuarantees: "inspect-compaction-guarantees",
  compactionCommunication: "inspect-compaction-communication",
  compactionError: "inspect-compaction-error",
  compactionLoading: "inspect-compaction-loading",
  payloadList: "inspect-payload-list",
  payloadListEmpty: "inspect-payload-list-empty",
  payloadNode: (key: string) => `inspect-payload-node-${key}`,
  payloadHeader: "inspect-payload-header",
  payloadHint: "inspect-payload-hint",
  payloadSearch: "inspect-payload-search",
  payloadCopy: "inspect-payload-copy",
  payloadEditor: "inspect-payload-editor",
  payloadPage: "inspect-payload-page",
  payloadLoadMore: "inspect-payload-load-more",
  payloadError: "inspect-payload-error",
  compareLeft: "inspect-compare-left",
  compareRight: "inspect-compare-right",
  compareOption: (side: "left" | "right", id: string) =>
    `inspect-compare-option-${side}-${id}`,
  compareSummary: "inspect-compare-summary",
  compareTools: "inspect-compare-tools",
  compareDiff: "inspect-compare-diff",
  compareDifference: (index: number) => `inspect-compare-difference-${index}`,
  compareEmpty: "inspect-compare-empty",
} as const;
