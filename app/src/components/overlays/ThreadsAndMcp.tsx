// ~keep
// 线程与 MCP 弹层：扁平会话列表（Fork 源标 + 搜索切换）与 5 态 MCP 面板（ready/starting/needs_auth/degraded/failed）。

import { computed, effect, signal, Text, View } from "nsh";
import { THREAD_STATUS_LABEL, type AppStore } from "../../store";
import { Badge, Button, Dialog, Icon, Input, SelectableList } from "../../ui";
import {
  classifyMcpState,
  MCP_PANEL_LABEL,
  MCP_PANEL_STATES,
  MCP_PANEL_TONE,
} from "../mcpState";
import { OVERLAY_IDS } from "./ids";

export function ThreadsAndMcp(props: { store: AppStore }) {
  const searchVisible = signal(true);
  const query = signal("");
  const highlightedIndex = signal(-1);
  const searchFocused = signal(false);

  effect(() => {
    void props.store.refreshThreads();
  });

  const threads = computed(() => {
    const needle = query().trim().toLowerCase();
    return props.store.threads().filter((thread) => {
      if (!needle) return true;
      const title = (thread.title ?? "").toLowerCase();
      const parent = (thread.parent_thread_id ?? "").toLowerCase();
      return (
        title.includes(needle) ||
        thread.thread_id.toLowerCase().includes(needle) ||
        parent.includes(needle)
      );
    });
  });

  const selectedIndex = () => {
    const rows = threads();
    if (rows.length === 0) return 0;
    const highlighted = highlightedIndex();
    if (highlighted >= 0 && highlighted < rows.length) return highlighted;
    const active = props.store.thread().thread_id;
    const index = rows.findIndex((thread) => thread.thread_id === active);
    return index >= 0 ? index : 0;
  };

  const openThread = (threadId: string) => {
    void props.store.switchThread(threadId).then((attached) => {
      if (!attached) return;
      props.store.dispatchNav({ type: "CLOSE_OVERLAY" });
      props.store.requestComposerFocus();
    });
  };

  return (
    <Dialog
      open={props.store.nav().overlay === "threadsAndMcp"}
      title="线程与 MCP"
      tone="primary"
      variant="floating"
      closeOnEscape={false}
      testID={OVERLAY_IDS.threadsAndMcp}
      onOpenChange={(event) => {
        if (!event.open) props.store.dispatchNav({ type: "CLOSE_OVERLAY" });
      }}
    >
      <View testID={OVERLAY_IDS.threadsSection} class="gap-1">
        <View class="flex-row items-center justify-between gap-2">
          <Text class="select-none text-xs font-semibold text-foreground">会话列表</Text>
          <Button
            testID={OVERLAY_IDS.threadsSearchToggle}
            variant="ghost"
            size="sm"
            label={searchVisible() ? "收起搜索" : "搜索"}
            selected={searchVisible()}
            onPress={() => searchVisible.update((open) => !open)}
          />
        </View>
        <If when={searchVisible()}>
          {() => (
            <Input
              testID={OVERLAY_IDS.threadsSearch}
              value={query()}
              placeholder="搜索标题 / 线程 ID / Fork 来源"
              autoFocus
              onChange={({ value }) => {
                query.set(value);
                highlightedIndex.set(-1);
              }}
              onFocus={() => searchFocused.set(true)}
              onBlur={() => searchFocused.set(false)}
              onSubmit={() => {
                const target = threads()[selectedIndex()];
                if (target) openThread(target.thread_id);
              }}
            />
          )}
        </If>
        <SelectableList
          items={() => threads()}
          keyOf={(thread) => thread.thread_id}
          selectedIndex={() => selectedIndex()}
          onSelectedIndexChange={(index) => highlightedIndex.set(index)}
          keyboardActive={() => searchFocused()}
          onActivate={(thread) => openThread(thread.thread_id)}
          itemTestID={(thread) => OVERLAY_IDS.threadRow(thread.thread_id)}
          itemAccessibilityLabel={(thread) => `切换会话 ${thread.title || thread.thread_id}`}
          empty={<Text class="select-none text-xs text-muted-foreground">暂无匹配会话</Text>}
          renderItem={(thread, { selected }) => {
            const current = () => props.store.thread().thread_id === thread.thread_id;
            return (
              <View class="w-full flex-row items-center justify-between gap-2">
                <View class="flex-row items-center gap-1.5">
                  <Icon
                    name={current() ? "ready" : "pending"}
                    tone={current() ? "primary" : "neutral"}
                    size="xs"
                  />
                  <Text
                    class={`select-none text-xs text-foreground ${
                      current() || selected ? "font-semibold" : ""
                    }`}
                  >
                    {thread.title || thread.thread_id}
                  </Text>
                  <If when={Boolean(thread.parent_thread_id)}>
                    {() => (
                      <View
                        testID={OVERLAY_IDS.threadForkSource(thread.thread_id)}
                        class="flex-row items-center gap-1"
                      >
                        <Icon name="branch" tone="skill" size="xs" />
                        <Text class="select-none text-xs text-skill">
                          {`Fork 自 ${thread.parent_thread_id}`}
                        </Text>
                      </View>
                    )}
                  </If>
                </View>
                <Text
                  class={`select-none text-xs ${
                    selected ? "text-foreground" : "text-muted-foreground"
                  }`}
                >
                  {THREAD_STATUS_LABEL[thread.status]}
                </Text>
              </View>
            );
          }}
        />
      </View>

      <View testID={OVERLAY_IDS.mcpSection} class="gap-1">
        <Text class="select-none text-xs font-semibold text-foreground">MCP 服务</Text>
        <View testID={OVERLAY_IDS.mcpStateLegend} class="flex-row flex-wrap items-center gap-1">
          <Each of={MCP_PANEL_STATES} key={(state) => state}>
            {(state) => (
              <Badge
                label={MCP_PANEL_LABEL[state()]}
                tone={MCP_PANEL_TONE[state()]}
                testID={OVERLAY_IDS.mcpLegend(state())}
              />
            )}
          </Each>
        </View>
        <If when={props.store.mcpStatuses().length === 0}>
          {() => (
            <Text class="select-none text-xs text-muted-foreground">尚未连接 MCP 服务器</Text>
          )}
        </If>
        <Each of={props.store.mcpStatuses()} key={(status) => status.server_id}>
          {(status) => {
            const state = () => classifyMcpState(status());
            return (
              <View
                testID={OVERLAY_IDS.mcpRow(status().server_id)}
                class="flex-row items-center justify-between gap-2 rounded-(--radius) bg-surface-code px-2 py-1"
              >
                <View class="flex-row items-center gap-1.5">
                  <Icon name="mcp" tone={MCP_PANEL_TONE[state()]} size="xs" />
                  <Text class="select-none text-xs font-semibold text-foreground">
                    {status().server_id}
                  </Text>
                  <View testID={OVERLAY_IDS.mcpState(status().server_id)}>
                    <Badge
                      label={MCP_PANEL_LABEL[state()]}
                      tone={MCP_PANEL_TONE[state()]}
                      subtle
                    />
                  </View>
                </View>
                <View class="flex-row items-center gap-2">
                  <Text class="select-none text-xs text-muted-foreground">
                    {`${status().tool_count} 个工具`}
                  </Text>
                  <If when={Boolean(status().last_error)}>
                    {() => (
                      <Text
                        class="select-text text-xs text-destructive"
                        style={{ numberOfLines: 1 }}
                      >
                        {status().last_error ?? ""}
                      </Text>
                    )}
                  </If>
                </View>
              </View>
            );
          }}
        </Each>
      </View>
    </Dialog>
  );
}
