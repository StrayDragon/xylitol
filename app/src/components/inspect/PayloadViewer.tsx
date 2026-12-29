// ~keep
// Inspect · 载荷 JSON：消费 debug.llm_trace 的 request_cas / wire_request_cas，经 EditorView(readonly/json/folding/search/flex-1) 展示与 CAS 分页。

import { Clipboard, computed, effect, signal, Text, View } from "nsh";
import { CAS_PAGE_MAX_BYTES, type AppStore } from "../../store";
import {
  Button,
  EditorView,
  Input,
  TreeView,
  safeAsyncHandler,
  type EditorSearch,
  type TreeItem,
} from "../../ui";
import { INSPECT_IDS } from "./ids";
import {
  collectPayloadEntries,
  formatByteSize,
  utf8ByteLength,
  type PayloadEntry,
} from "./trace";
import { buildTraceTree } from "../../selectors";

export function PayloadViewer(props: { store: AppStore }) {
  const tree = computed(() => buildTraceTree(props.store.rawFacts()));
  const entries = computed(() => collectPayloadEntries(tree()));
  const selectedKey = signal<string | null>(null);
  const rawContent = signal("");
  const loadedBytes = signal(0);
  const totalBytes = signal(0);
  const truncated = signal(false);
  const errorText = signal("");
  const searchQuery = signal("");

  // ~keep 组件级单调序号 + 查询键：切换节点或再次分页后，旧异步响应一律丢弃，避免回写覆盖当前内容。
  let readSeq = 0;
  let readKey = "";

  const selectedEntry = computed<PayloadEntry | null>(() => {
    const list = entries();
    const key = selectedKey();
    if (key) {
      const found = list.find((entry) => entry.key === key);
      if (found) return found;
    }
    return list.length > 0 ? list[0] : null;
  });

  const items = computed<TreeItem[]>(() =>
    entries().map((entry) => ({ id: entry.key, label: entry.label })),
  );

  effect(() => {
    const list = entries();
    const key = selectedKey();
    if (list.length === 0) {
      if (key !== null) selectedKey.set(null);
      return;
    }
    if (!key || !list.some((entry) => entry.key === key)) {
      selectedKey.set(list[0].key);
    }
  });

  const loadPage = async (
    entry: PayloadEntry,
    offset: number,
    append: boolean,
  ) => {
    readSeq += 1;
    const seq = readSeq;
    const key = `${entry.key}:${entry.casRef.blake3}:${offset}`;
    readKey = key;
    const response = await props.store.readCasBlob(
      entry.casRef.blake3,
      offset,
      CAS_PAGE_MAX_BYTES,
    );
    if (seq !== readSeq || readKey !== key) return;
    if (selectedEntry()?.key !== entry.key) return;
    if (!response) {
      errorText.set("读取载荷失败，请稍后重试");
      return;
    }
    errorText.set("");
    const nextRaw = append ? `${rawContent()}${response.content}` : response.content;
    rawContent.set(nextRaw);
    loadedBytes.set(response.offset + utf8ByteLength(response.content));
    totalBytes.set(response.byte_len);
    truncated.set(response.truncated);
  };

  // ~keep 仅当选中载荷的 key/blake3 真实切换时重拉第 0 页，避免无关新事实到达冲掉已翻页内容。
  let activeLoadedId: string | null = null;
  effect(() => {
    const entry = selectedEntry();
    const nextId = entry ? `${entry.key}:${entry.casRef.blake3}` : null;
    if (nextId === activeLoadedId) return;
    activeLoadedId = nextId;
    rawContent.set("");
    loadedBytes.set(0);
    totalBytes.set(entry?.casRef.byte_len ?? 0);
    truncated.set(false);
    errorText.set("");
    if (!entry) return;
    void loadPage(entry, 0, false);
  });

  const displayContent = computed(() => {
    const raw = rawContent();
    if (!raw) return "";
    try {
      return JSON.stringify(JSON.parse(raw), null, 2);
    } catch {
      return raw;
    }
  });

  const search = computed<EditorSearch | null>(() => {
    const query = searchQuery().trim();
    return query.length > 0 ? { query } : null;
  });

  const loadMore = () => {
    const entry = selectedEntry();
    if (!entry || !truncated()) return;
    void loadPage(entry, loadedBytes(), true);
  };

  const copyJson = safeAsyncHandler(async () => {
    try {
      await Clipboard.writeText(displayContent());
    } catch {
      // ~keep 终端/测试环境可能不提供剪贴板通道，复制失败不阻塞提示反馈。
    }
    props.store.pushToast("已复制 JSON", "success");
  });

  const headerLabel = () => {
    const entry = selectedEntry();
    return entry ? entry.label : "暂无载荷";
  };

  return (
    <View
      testID={INSPECT_IDS.view("payloadViewer")}
      class="flex-1 flex-row gap-2 p-2"
    >
      <View class="flex-1 gap-1">
        <Text class="select-none text-xs font-semibold text-foreground">
          LLM 载荷节点
        </Text>
        <TreeView
          testID={INSPECT_IDS.payloadList}
          items={items()}
          selected={selectedKey()}
          accessibilityLabel="LLM 载荷节点"
          empty={
            <Text
              testID={INSPECT_IDS.payloadListEmpty}
              class="text-xs text-muted-foreground"
            >
              暂无 LLM 载荷
            </Text>
          }
          renderItem={(entry) => (
            <Text
              testID={INSPECT_IDS.payloadNode(entry.id)}
              class="select-none text-xs text-foreground"
            >
              {entry.label}
            </Text>
          )}
          onSelectedChange={(id) => selectedKey.set(id)}
        />
      </View>
      <View class="flex-1 gap-1">
        <View class="flex-row flex-wrap items-center justify-between gap-2">
          <Text
            testID={INSPECT_IDS.payloadHeader}
            class="select-text text-xs font-semibold text-primary"
          >
            {headerLabel()}
          </Text>
          <View class="flex-row items-center gap-2">
            <Input
              testID={INSPECT_IDS.payloadSearch}
              value={searchQuery()}
              placeholder="搜索 JSON"
              onChange={({ value }) => searchQuery.set(value)}
            />
            <Button
              testID={INSPECT_IDS.payloadCopy}
              label="复制 JSON"
              variant="ghost"
              size="sm"
              onPress={copyJson}
            />
          </View>
        </View>
        <Text
          testID={INSPECT_IDS.payloadHint}
          class="select-none text-xs text-muted-foreground"
        >
          Ctrl+Shift+[ / ] 折叠/展开代码块
        </Text>
        <If when={truncated()}>
          {() => (
            <Text
              testID={INSPECT_IDS.payloadTruncated}
              class="select-none text-xs text-warning"
            >
              载荷较大，当前仅格式化已加载分页；加载下一页可查看后续内容
            </Text>
          )}
        </If>
        <If when={errorText().length > 0}>
          {() => (
            <Text
              testID={INSPECT_IDS.payloadError}
              class="text-xs text-destructive"
            >
              {errorText()}
            </Text>
          )}
        </If>
        <View class="flex-1 min-h-0">
          <EditorView
            testID={INSPECT_IDS.payloadEditor}
            value={displayContent()}
            readonly
            language="json"
            folding
            search={search()}
            class="flex-1"
          />
        </View>
        <View class="flex-row items-center justify-between gap-2">
          <Text
            testID={INSPECT_IDS.payloadPage}
            class="text-xs text-muted-foreground"
          >
            {`cas.read 分页 · 已载 ${formatByteSize(loadedBytes())} / ${formatByteSize(totalBytes())}`}
          </Text>
          <Button
            testID={INSPECT_IDS.payloadLoadMore}
            label="加载下一页"
            variant="secondary"
            size="sm"
            disabled={!truncated()}
            onPress={loadMore}
          />
        </View>
      </View>
    </View>
  );
}
