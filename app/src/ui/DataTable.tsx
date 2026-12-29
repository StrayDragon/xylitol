// ~keep
// 受控数据表视图：包裹 nsh/base Table 原语族，统一表格语义与表头/单元格视觉，供 SurfaceCard 等 Feature Views 消费。

import { Text, View } from "nsh";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "nsh/base";

export interface UiDataTableProps {
  accessibilityLabel?: string;
  headers: readonly string[];
  rows: readonly (readonly string[])[];
  class?: string;
}

export function DataTable(props: UiDataTableProps) {
  return (
    <View class="gap-0">
      <Table
        accessibilityLabel={props.accessibilityLabel ?? "表格"}
        class={`flex-col gap-0 ${props.class ?? ""}`}
      >
        <If when={props.headers.length > 0}>
          {() => (
            <TableHeader>
              <TableRow class="flex-row">
                <Each of={props.headers} key="index">
                  {(header) => (
                    <TableHead class="flex-1 bg-surface-code px-2 py-0.5">
                      <Text class="text-xs font-semibold text-foreground">
                        {header()}
                      </Text>
                    </TableHead>
                  )}
                </Each>
              </TableRow>
            </TableHeader>
          )}
        </If>
        <TableBody class="gap-0">
          <Each of={props.rows} key="index">
            {(row) => (
              <TableRow class="flex-row">
                <Each of={row()} key="index">
                  {(cell) => (
                    <TableCell class="flex-1 px-2 py-0.5">
                      <Text class="select-text text-xs text-foreground">
                        {cell()}
                      </Text>
                    </TableCell>
                  )}
                </Each>
              </TableRow>
            )}
          </Each>
        </TableBody>
      </Table>
    </View>
  );
}
