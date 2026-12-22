// ~keep
// 声明式 Surface 卡原语：审批卡与 Diff 卡都由同一份结构化 payload 渲染，
// 不含任何可执行动态 TSX。TUI 与 Web 走同一份代码，布局差异只由 nsh 的 Cell 规则承担。

import { Text, View } from "nsh";
import type { ApprovalPayload, DiffFile, DiffLine, DiffPayload, SurfacePayload } from "../mock";

const RISK_LABEL: Record<ApprovalPayload["risk"], string> = {
  low: "低风险",
  medium: "中风险",
  high: "高风险",
};

const STATUS_MARK: Record<DiffFile["status"], string> = {
  added: "A",
  modified: "M",
  deleted: "D",
};

export function SurfaceCard(props: {
  payload: SurfacePayload;
  onDecide: (actionId: string) => void;
}) {
  return (
    <View testID="surface-card" class="gap-2 rounded-md border border-border px-3 py-2">
      <Text testID="surface-title" class="text-sm font-semibold text-foreground">
        {props.payload.title}
      </Text>
      {props.payload.kind === "approval" ? ApprovalBody(props.payload, props.onDecide) : DiffBody(props.payload)}
    </View>
  );
}

function ApprovalBody(payload: ApprovalPayload, onDecide: (actionId: string) => void) {
  return (
    <View class="gap-2">
      <Text testID="surface-detail" class="text-xs text-muted-foreground">
        {`${payload.tool} · ${RISK_LABEL[payload.risk]} · ${payload.summary}`}
      </Text>
      <View class="flex-row gap-2">
        {payload.actions.map((action) => (
          <View
            testID={`approval-${action.id}`}
            role="button"
            accessibilityLabel={action.label}
            class={
              action.role === "destructive"
                ? "rounded border border-border px-2 py-1 active:opacity-70"
                : "rounded bg-primary px-2 py-1 active:opacity-70"
            }
            onPress={() => onDecide(action.id)}
          >
            <Text
              class={
                action.role === "destructive"
                  ? "text-sm text-foreground"
                  : "text-sm text-primary-foreground"
              }
            >
              {action.label}
            </Text>
          </View>
        ))}
      </View>
    </View>
  );
}

function DiffBody(payload: DiffPayload) {
  return (
    <View class="gap-1">
      {payload.files.map((file) => (
        <View class="gap-1">
          <Text class="text-xs text-muted-foreground">{`${STATUS_MARK[file.status]} ${file.path}`}</Text>
          {file.lines.map((line) => (
            <Text class={lineClass(line)}>{`${lineSign(line.kind)} ${line.text}`}</Text>
          ))}
        </View>
      ))}
    </View>
  );
}

function lineSign(kind: DiffLine["kind"]): string {
  if (kind === "add") return "+";
  if (kind === "del") return "-";
  return " ";
}

function lineClass(line: DiffLine): string {
  if (line.kind === "add") return "text-xs text-foreground";
  if (line.kind === "del") return "text-xs text-muted-foreground line-through";
  return "text-xs text-muted-foreground";
}
