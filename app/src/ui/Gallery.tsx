// ~keep
// UI Foundation 活体榜样画廊：全部经 src/ui/ 出口组装，供 nsh run / nsh test 实时检验 6 色相带、跨端图标、Tabs、CollapsibleRow、异常隔离与右上角 Toast 避让。

import { mount, signal, Text, View, type ViewRef } from "nsh";
import type { ToastItem } from "../store";
import {
  Badge,
  Button,
  Checkbox,
  CollapsibleRow,
  createInputAnchorHandle,
  Dialog,
  EditorView,
  FacetSurface,
  GridViewMenu,
  ICON_TABLES,
  Icon,
  Input,
  INPUT_ANCHOR_CONTEXT,
  Link,
  Menu,
  Radio,
  RadioGroup,
  ResizeHandle,
  Tabs,
  ToastOverlay,
  TreeView,
  type IconName,
  type SemanticTone,
} from "./index";

export const GALLERY_IDS = {
  tabs: "gallery-tabs",
  exemplarFacet: "exemplar-facet",
  exemplarBadge: "exemplar-badge",
  exemplarCaught: "exemplar-caught",
  exemplarBtn: "exemplar-btn",
  collapsible: "gallery-collapsible",
  collapsibleTrigger: "gallery-collapsible-trigger",
  collapsibleBody: "gallery-collapsible-body",
  exemplarChip: "exemplar-chip",
  checkbox: "gallery-checkbox",
  checkboxLabel: "gallery-checkbox-label",
  tones: "gallery-tones",
  icons: "gallery-icons",
  tree: "gallery-tree",
  treeView: "gallery-tree-view",
  editor: "gallery-editor",
  draftEcho: "draft-echo",
  bottomInput: "bottom-input",
  radioGroup: "gallery-radio-group",
  radio: (id: string) => `gallery-radio-${id}`,
  radioEcho: "gallery-radio-echo",
  link: "gallery-link",
  widgets: "gallery-widgets",
  dialogOpen: "gallery-dialog-open",
  dialog: "gallery-dialog",
  menuTrigger: "gallery-menu-trigger",
  menu: "gallery-menu",
  gridMenuTrigger: "gallery-grid-menu-trigger",
  gridMenu: "gallery-grid-menu",
  resize: "gallery-resize",
  resizeValue: "gallery-resize-value",
} as const;

const GALLERY_RADIOS = [
  { value: "stable", label: "稳定通道" },
  { value: "canary", label: "预览通道" },
] as const;

const GALLERY_TONES: readonly SemanticTone[] = [
  "neutral",
  "primary",
  "success",
  "skill",
  "warning",
  "danger",
];

const GALLERY_ICON_KEYS = Object.keys(ICON_TABLES.unicode) as IconName[];

const GALLERY_TABS = [
  { id: "trace", label: "轨迹与变更" },
  { id: "payload", label: "载荷 JSON" },
  { id: "compare", label: "并排对比" },
] as const;

const GALLERY_TREE = [
  {
    id: "threads",
    label: "线程",
    children: [
      { id: "tree-thread-1", label: "nsh 跨端主干" },
      { id: "tree-thread-2", label: "发布清单" },
    ],
  },
  {
    id: "mcp",
    label: "MCP & Skills",
    children: [{ id: "tree-mcp-1", label: "本地服务" }],
  },
];

export function UiGallery() {
  const caught = signal("");
  const draft = signal("");
  const activeTab = signal("trace");
  const detailsOpen = signal(false);
  const checked = signal(false);
  const choice = signal("stable");
  const treeSelected = signal("tree-thread-1");
  const treeExpanded = signal(["threads"]);
  const editorText = signal("# 草稿");
  const dialogOpen = signal(false);
  const menuOpen = signal(false);
  const gridMenuOpen = signal(false);
  const resizeWidth = signal(200);
  const toasts = signal<ToastItem[]>([
    { id: "gallery_1", message: "已复制", variant: "success", created_at_ms: 1 },
  ]);
  const inputAnchor = createInputAnchorHandle();

  return (
    <INPUT_ANCHOR_CONTEXT.Provider value={inputAnchor}>
    <View class="flex-1 bg-background">
      <View class="flex-1 gap-2 p-2">
        <Tabs
          testID={GALLERY_IDS.tabs}
          items={GALLERY_TABS}
          selectedId={activeTab()}
          onSelect={(id) => activeTab.set(id)}
        />
        <FacetSurface testID={GALLERY_IDS.exemplarFacet} tone="skill">
          <View class="flex-row items-center gap-2">
            <Icon name="skill" tone="skill" size="sm" />
            <Badge testID={GALLERY_IDS.exemplarBadge} label="skill" tone="skill" />
            <Text testID={GALLERY_IDS.exemplarCaught} class="text-xs text-muted-foreground">
              {caught() || activeTab()}
            </Text>
          </View>
          <Button
            testID={GALLERY_IDS.exemplarBtn}
            label="触发动作"
            variant="primary"
            onPress={() => {
              throw new Error("handler-failed");
            }}
            onError={(msg) => caught.set(msg)}
          />
        </FacetSurface>
        <CollapsibleRow
          testID={GALLERY_IDS.collapsible}
          triggerTestID={GALLERY_IDS.collapsibleTrigger}
          open={detailsOpen()}
          title="折叠行示例"
          detail="· 示例摘要"
          meta="示例摘要"
          statusIcon="check"
          statusTone="success"
          onToggle={() => detailsOpen.update((v) => !v)}
        >
          <Text testID={GALLERY_IDS.collapsibleBody} class="text-xs text-muted-foreground">
            展开正文内容
          </Text>
        </CollapsibleRow>
        <Button
          testID={GALLERY_IDS.exemplarChip}
          label="附件芯片示例"
          variant="ghost"
          class="flex-row items-center gap-1"
        >
          <View class="flex-row items-center gap-1">
            <Icon name="file" tone="primary" size="xs" />
            <Text class="text-xs text-foreground">附件芯片</Text>
          </View>
        </Button>
        <Checkbox
          testID={GALLERY_IDS.checkbox}
          checked={checked()}
          onCheckedChange={(value) => checked.set(value)}
        >
          <Text testID={GALLERY_IDS.checkboxLabel} class="text-xs text-foreground">
            {checked() ? "已勾选" : "未勾选"}
          </Text>
        </Checkbox>
        <View class="gap-1">
          <RadioGroup
            testID={GALLERY_IDS.radioGroup}
            axis="vertical"
            accessibilityLabel="发布通道"
          >
            <Each of={GALLERY_RADIOS} key={(item) => item.value}>
              {(item) => (
                <Radio
                  testID={GALLERY_IDS.radio(item().value)}
                  label={item().label}
                  checked={choice() === item().value}
                  onCheckedChange={(next) => {
                    if (next) choice.set(item().value);
                  }}
                />
              )}
            </Each>
          </RadioGroup>
          <Text testID={GALLERY_IDS.radioEcho} class="text-xs text-muted-foreground">
            {choice()}
          </Text>
          <Link testID={GALLERY_IDS.link} href="https://example.com/xylitol">
            <Text class="text-xs text-primary underline">外部链接示例</Text>
          </Link>
        </View>
        <View testID={GALLERY_IDS.tones} class="flex-row flex-wrap gap-1">
          <Each of={GALLERY_TONES} key={(tone) => tone}>
            {(tone) => <Badge label={tone()} tone={tone()} subtle />}
          </Each>
        </View>
        <View testID={GALLERY_IDS.icons} class="flex-row flex-wrap gap-1">
          <Each of={GALLERY_ICON_KEYS} key={(key) => key}>
            {(key) => (
              <View class="flex-row items-center gap-1">
                <Icon name={key()} tone="neutral" size="xs" />
                <Text class="text-xs text-foreground">{key()}</Text>
              </View>
            )}
          </Each>
        </View>
        <View testID={GALLERY_IDS.widgets} class="gap-1">
          <View class="flex-row flex-wrap items-center gap-2">
            <Button
              testID={GALLERY_IDS.dialogOpen}
              label="打开 Dialog 标本"
              variant="secondary"
              onPress={() => dialogOpen.set(true)}
            />
            <Menu
              testID={GALLERY_IDS.menu}
              open={menuOpen()}
              accessibilityLabel="菜单标本"
              items={[
                { id: "stable", label: "稳定通道", selected: true },
                { id: "canary", label: "预览通道" },
              ]}
              trigger={
                <Button
                  testID={GALLERY_IDS.menuTrigger}
                  label="打开菜单标本"
                  variant="secondary"
                  onPress={() => menuOpen.update((open) => !open)}
                />
              }
              onOpenChange={(open) => menuOpen.set(open)}
              onSelect={() => menuOpen.set(false)}
            />
            <GridViewMenu
              open={gridMenuOpen()}
              trigger={
                <Button
                  testID={GALLERY_IDS.gridMenuTrigger}
                  label="打开网格标本"
                  variant="secondary"
                  onPress={() => gridMenuOpen.update((open) => !open)}
                />
              }
              accessibilityLabel="网格菜单标本"
              items={[
                {
                  id: "threads",
                  label: "Threads",
                  accessibilityLabel: "切换到 Threads",
                  selected: true,
                  splitActionLabel: "+分屏",
                },
                { id: "mcp", label: "MCP & Skills", accessibilityLabel: "切换到 MCP & Skills" },
                { id: "files", label: "Files", accessibilityLabel: "切换到 Files" },
                { id: "outline", label: "Outline", accessibilityLabel: "切换到 Outline" },
              ]}
              page={0}
              pageCount={1}
              initialPage={0}
              columns={2}
              onPageChange={() => undefined}
              onOpenChange={(open) => gridMenuOpen.set(open)}
              onSelect={() => gridMenuOpen.set(false)}
              onSplit={() => gridMenuOpen.set(false)}
              testID={GALLERY_IDS.gridMenu}
            />
          </View>
          <View class="flex-row items-stretch gap-1" style={{ height: 64 }}>
            <View class="bg-surface-code" style={{ width: resizeWidth() }} />
            <ResizeHandle
              testID={GALLERY_IDS.resize}
              orientation="vertical"
              valuePt={resizeWidth()}
              minPt={120}
              maxPt={280}
              stepPt={8}
              accessibilityLabel="调整标本宽度"
              onChange={(value) => resizeWidth.set(value)}
            />
            <Text testID={GALLERY_IDS.resizeValue} class="text-xs text-muted-foreground">
              {String(Math.round(resizeWidth()))}
            </Text>
          </View>
        </View>
        <View testID={GALLERY_IDS.tree} style={{ height: 96 }}>
          <TreeView
            testID={GALLERY_IDS.treeView}
            items={GALLERY_TREE}
            selected={treeSelected()}
            expanded={treeExpanded()}
            onSelectedChange={(id) => treeSelected.set(id)}
            onExpandedChange={(ids) => treeExpanded.set(ids)}
          />
        </View>
        <EditorView
          testID={GALLERY_IDS.editor}
          value={editorText()}
          height={72}
          onChange={(value) => editorText.set(value)}
        />
      </View>
      <View
        class="px-2 py-1"
        ref={(node: ViewRef) => {
          inputAnchor.node.set(node);
        }}
        onLayout={(event) => {
          inputAnchor.width.set(event.bounds.size.width);
        }}
      >
        <Text testID={GALLERY_IDS.draftEcho} class="text-xs text-muted-foreground">
          {draft()}
        </Text>
        <Input
          testID={GALLERY_IDS.bottomInput}
          value={draft()}
          placeholder="type"
          autoFocus
          onChange={({ value }) => draft.set(value)}
        />
      </View>
      <ToastOverlay toasts={toasts} headerVisible={() => false} />
      <Dialog
        testID={GALLERY_IDS.dialog}
        open={dialogOpen()}
        title="Dialog 标本"
        variant="floating"
        onOpenChange={(event) => {
          if (!event.open) dialogOpen.set(false);
        }}
      >
        <Text class="text-xs text-foreground">对话框内容标本</Text>
      </Dialog>
    </View>
    </INPUT_ANCHOR_CONTEXT.Provider>
  );
}

mount(UiGallery);
