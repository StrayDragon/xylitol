// ~keep
// Composer：左侧恒定提示符、多行输入与历史、三色补全、粘贴折叠与多模态附件、Running 键位、Follow-up 队列气泡与统一 Esc 路由。

import { computed, effect, keymap, signal, Text, View, type PasteEvent } from "nsh";
import { COMMANDS, commandArguments, findCommand } from "../commands";
import { ACTION_IDS } from "../keymap";
import { DOCK_MIN_COLS } from "../navigation";
import { filterCompletions } from "../selectors";
import type { AppStore, FollowUpItem } from "../store";
import {
  Button,
  FacetSurface,
  Icon,
  Input,
  TONE_CLASSES,
  safeHandler,
  type IconName,
  type SemanticTone,
} from "../ui";
import { runCommand } from "./commandRunner";
import { shortcutLabel } from "./shortcutLabel";

export const COMPOSER_IDS = {
  root: "composer",
  followupPaused: "followup-paused",
  followupResume: "followup-resume",
  followupQueue: "followup-queue",
  followupItem: (id: string) => `followup-item-${id}`,
  followupPromote: (id: string) => `followup-promote-${id}`,
  followupEdit: (id: string) => `followup-edit-${id}`,
  followupRemove: (id: string) => `followup-remove-${id}`,
  completion: "composer-completion",
  completionItem: (key: string) => `completion-item-${key}`,
  chips: "composer-chips",
  pasteChipToggle: (id: string) => `paste-chip-toggle-${id}`,
  pasteChipRemove: (id: string) => `paste-chip-remove-${id}`,
  attachmentRemove: (blake3: string) => `attachment-remove-${blake3}`,
  prompt: "composer-prompt",
  input: "composer-input",
} as const;

interface CompletionRow {
  key: string;
  label: string;
  description: string;
  tone: SemanticTone;
  accept: string;
}

function tokenFromDraft(draft: string): string {
  const match = /(?:^|\s)([/@$][^\s]*)$/.exec(draft);
  return match ? match[1] : "";
}

function formatByteSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KiB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MiB`;
}

function uint8ToBase64(bytes: Uint8Array): string {
  let binary = "";
  const chunk = 0x8000;
  for (let offset = 0; offset < bytes.length; offset += chunk) {
    const slice = bytes.subarray(offset, offset + chunk);
    for (let index = 0; index < slice.length; index += 1) {
      binary += String.fromCharCode(slice[index]);
    }
  }
  return btoa(binary);
}

function completionIcon(tone: SemanticTone): IconName {
  if (tone === "success") return "file";
  if (tone === "skill") return "skill";
  return "prompt";
}

function completionKindLabel(tone: SemanticTone): string {
  if (tone === "success") return "文件";
  if (tone === "skill") return "技能";
  return "命令";
}

function textColumns(value: string): number {
  let columns = 0;
  for (const char of value) {
    const code = char.codePointAt(0) ?? 0;
    const wide =
      (code >= 0x1100 && code <= 0x115f) ||
      (code >= 0x2e80 && code <= 0xa4cf) ||
      (code >= 0xac00 && code <= 0xd7a3) ||
      (code >= 0xf900 && code <= 0xfaff) ||
      (code >= 0xfe30 && code <= 0xfe4f) ||
      (code >= 0xff00 && code <= 0xff60) ||
      (code >= 0xffe0 && code <= 0xffe6);
    columns += wide ? 2 : 1;
  }
  return columns;
}

export function Composer(props: { store: AppStore }) {
  const completionIndex = signal(0);
  const dismissedToken = signal("");
  const historyIndex = signal(-1);
  const selectionStart = signal(0);
  const selectionEnd = signal(0);

  const threadId = () => props.store.thread().thread_id || "th_local_1";
  const isRunning = () => props.store.nav().context.isRunning;
  const queue = computed(() => props.store.followUpsFor(threadId()));
  const queuePaused = computed(() => Boolean(props.store.followUpPaused()[threadId()]));

  const completionRows = computed<CompletionRow[]>(() => {
    const token = tokenFromDraft(props.store.composerDraft());
    if (!token) return [];
    const trigger = token[0];
    if (trigger === "/") {
      return filterCompletions("command", token, COMMANDS).map((command) => ({
        key: command.id,
        label: command.name,
        description: command.description,
        tone: "primary" as SemanticTone,
        accept: `${command.name} `,
      }));
    }
    if (trigger === "@") {
      return filterCompletions("file", token, props.store.completionFiles()).map((file) => ({
        key: file.path,
        label: `@${file.path}`,
        description: "文件",
        tone: "success" as SemanticTone,
        accept: `@${file.path} `,
      }));
    }
    if (trigger === "$") {
      return filterCompletions("skill", token, props.store.completionSkills()).map((skill) => ({
        key: skill.name,
        label: `$${skill.name}`,
        description: (skill.description ?? "").split("\n")[0] ?? "",
        tone: "skill" as SemanticTone,
        accept: `$${skill.name} `,
      }));
    }
    return [];
  });

  const hasSelection = () => selectionEnd() > selectionStart();

  const acceptSelection = () => {
    if (props.store.nav().overlay !== "completion") return;
    const rows = completionRows();
    if (rows.length === 0) return;
    const index = Math.min(Math.max(completionIndex(), 0), rows.length - 1);
    const row = rows[index];
    const draft = props.store.composerDraft();
    const match = /(?:^|\s)([/@$][^\s]*)$/.exec(draft);
    if (match) {
      const start = draft.length - match[1].length;
      props.store.setComposerDraft(`${draft.slice(0, start)}${row.accept}`);
    }
    props.store.requestComposerFocus();
  };

  const moveCompletion = (delta: number) => {
    const rows = completionRows();
    if (rows.length === 0) return;
    const next = (completionIndex() + delta + rows.length) % rows.length;
    completionIndex.set(next);
  };

  const insertNewline = () => {
    historyIndex.set(-1);
    props.store.setComposerDraft(`${props.store.composerDraft()}\n`);
  };

  const navigateHistory = (direction: -1 | 1) => {
    if (props.store.nav().overlay === "completion") {
      moveCompletion(direction);
      return;
    }
    const history = props.store.composerHistory();
    if (history.length === 0) return;
    let index = historyIndex();
    if (direction < 0) {
      if (index < 0) {
        if (props.store.composerDraft().trim().length > 0) return;
        index = history.length - 1;
      } else if (index > 0) {
        index -= 1;
      }
      historyIndex.set(index);
      props.store.setComposerDraft(history[index]);
      return;
    }
    if (index < 0) return;
    if (index >= history.length - 1) {
      historyIndex.set(-1);
      props.store.setComposerDraft("");
      return;
    }
    index += 1;
    historyIndex.set(index);
    props.store.setComposerDraft(history[index]);
  };

  const buildContent = (): string => {
    const draft = props.store.composerDraft().trim();
    const chips = props.store.composerPasteChips().map((chip) => chip.text.trim());
    return [...chips, draft].filter((part) => part.length > 0).join("\n").trim();
  };

  const submitDraft = (raw: string) => {
    if (props.store.isReadOnly()) return;
    const chips = props.store.composerPasteChips().map((chip) => chip.text.trim());
    const draft = raw.trim();
    const content = [...chips, draft].filter((part) => part.length > 0).join("\n").trim();
    if (!content) return;
    const command = findCommand(content);
    if (command) {
      props.store.pushComposerHistory(content);
      props.store.clearComposerDraft();
      historyIndex.set(-1);
      runCommand(props.store, command, commandArguments(content));
      return;
    }
    const attachments = props.store.composerAttachments();
    props.store.submit(content, attachments.length > 0 ? attachments : undefined);
    props.store.pushComposerHistory(content);
    props.store.clearComposerDraft();
    historyIndex.set(-1);
    props.store.dispatchNav({ type: "SUBMIT_PROMPT" });
  };

  const handleSubmit = (raw: string) => {
    if (props.store.nav().overlay === "completion") {
      acceptSelection();
      return;
    }
    submitDraft(raw);
  };

  const enqueueCurrent = () => {
    if (props.store.isReadOnly()) return;
    const content = buildContent();
    if (!content) return;
    const attachments = props.store.composerAttachments();
    const item = props.store.enqueueFollowUp(
      threadId(),
      content,
      attachments.length > 0 ? attachments : undefined,
    );
    if (!item) return;
    props.store.clearComposerDraft();
    historyIndex.set(-1);
    if (!isRunning()) {
      void props.store.resumeFollowUpQueue(threadId());
    }
  };

  const promoteNext = () => {
    if (props.store.isReadOnly()) return;
    const list = props.store.followUpsFor(threadId());
    if (list.length > 0) {
      void props.store.promoteFollowUp(threadId(), list[0].id);
      return;
    }
    if (buildContent()) submitDraft(props.store.composerDraft());
  };

  const editQueuedItem = (item: FollowUpItem) => {
    props.store.setComposerDraft(item.content);
    for (const ref of item.attachments ?? []) {
      props.store.addComposerAttachment(ref);
    }
    props.store.removeFollowUp(item.thread_id, item.id);
    props.store.requestComposerFocus();
  };

  const uploadPastedFiles = async (files: File[]) => {
    for (const file of files) {
      try {
        const buffer = await file.arrayBuffer();
        const data = uint8ToBase64(new Uint8Array(buffer));
        const ref = await props.store.putCasBlob({
          data_base64: data,
          content_type: file.type || "application/octet-stream",
          filename: file.name || null,
        });
        if (ref) props.store.addComposerAttachment(ref);
      } catch (err) {
        props.store.pushToast(
          `附件读取失败：${err instanceof Error ? err.message : String(err)}`,
          "error",
        );
      }
    }
  };

  const handlePaste = (event: PasteEvent) => {
    if (props.store.isReadOnly()) return;
    if (event.tooLarge.length > 0) {
      props.store.pushToast(`粘贴文件过大：${event.tooLarge[0].name}`, "error");
    }
    if (event.files.length > 0) {
      void uploadPastedFiles(event.files);
    }
    if (event.uris.length > 0 && event.files.length === 0 && event.text === "") {
      props.store.pushToast("不支持本地文件路径粘贴", "error");
    }
    const text = event.text ?? "";
    if (text.length === 0) return;
    if (text.split("\n").length > 10) {
      props.store.addComposerPasteChip(text);
      return;
    }
    props.store.setComposerDraft(`${props.store.composerDraft()}${text}`);
  };

  // ~keep 补全浮层由单真源 overlay 状态驱动，不占用 5 级 Esc 优先序；Esc 关闭后同一 token 不自动弹回。
  let previousOverlay = "none";
  effect(() => {
    const draft = props.store.composerDraft();
    const token = tokenFromDraft(draft);
    const overlay = props.store.nav().overlay;
    if (previousOverlay === "completion" && overlay === "none" && token) {
      dismissedToken.set(token);
    }
    previousOverlay = overlay;
    if (!token) {
      if (dismissedToken() !== "") dismissedToken.set("");
      if (overlay === "completion") {
        props.store.dispatchNav({ type: "CLOSE_OVERLAY" });
      }
      return;
    }
    if (token.startsWith("@")) {
      void props.store.listProjectFiles(token.slice(1));
    } else if (token.startsWith("$")) {
      void props.store.listSkills();
    }
    if (overlay === "none" && dismissedToken() !== token) {
      props.store.dispatchNav({ type: "OPEN_OVERLAY", kind: "completion" });
    }
  });

  let lastCompletionToken = "";
  effect(() => {
    const token = tokenFromDraft(props.store.composerDraft());
    if (token !== lastCompletionToken) {
      lastCompletionToken = token;
      completionIndex.set(0);
    }
  });

  effect(() => {
    if (props.store.composerDraft() === "") historyIndex.set(-1);
  });

  effect(() => {
    const rows = completionRows();
    const index = completionIndex();
    if (rows.length === 0) {
      if (index !== 0) completionIndex.set(0);
    } else if (index >= rows.length) {
      completionIndex.set(0);
    }
  });

  // ~keep 键位按 store.keybindings 动态注册；仅在无模态浮层时生效，避免弹窗内输入被底层 Composer 截获。
  effect(() => {
    const overlay = props.store.nav().overlay;
    if (overlay !== "none" && overlay !== "completion") return;
    const rows = props.store.keybindings();
    const handlers: Record<string, () => void> = {
      [ACTION_IDS.composerFollowUp]: enqueueCurrent,
      [ACTION_IDS.composerNewline]: insertNewline,
      [ACTION_IDS.composerNewlineFallback]: insertNewline,
      [ACTION_IDS.composerHistoryPrev]: () => navigateHistory(-1),
      [ACTION_IDS.composerHistoryNext]: () => navigateHistory(1),
      [ACTION_IDS.followUpPromote]: promoteNext,
    };
    const unbinds: Array<() => void> = [];
    for (const row of rows) {
      const handler = handlers[row.actionId];
      if (!handler) continue;
      const passThrough =
        row.actionId === ACTION_IDS.composerHistoryPrev ||
        row.actionId === ACTION_IDS.composerHistoryNext;
      try {
        unbinds.push(
          keymap.bind(row.binding, safeHandler(handler), {
            when: "always",
            passThrough,
            repeat: passThrough,
          }),
        );
      } catch {
        // ~keep 保留键与非法键位在 setKeybinding 入库时已拦截，此处只防御原生拒绝。
      }
    }
    return () => {
      for (const unbind of unbinds) unbind();
    };
  });

  // ~keep Tab 仅在补全浮层打开时拦截采纳，其余时刻保持原生键盘焦点循环不被吞键。
  effect(() => {
    if (props.store.nav().overlay !== "completion") return;
    return keymap.bind(
      "tab",
      safeHandler(() => acceptSelection()),
      { when: "always" },
    );
  });

  effect(() => {
    return keymap.bind(
      "ctrl+c",
      safeHandler(() => {
        if (hasSelection()) return;
        if (props.store.nav().context.isRunning) props.store.cancel();
      }),
      { when: "always", passThrough: true },
    );
  });

  const hintBudgetCols = () => {
    const context = props.store.nav().context;
    let cols = context.viewportCols;
    if (cols >= DOCK_MIN_COLS) {
      if (context.docks.left.open) cols -= 28;
      if (context.docks.right.open) cols -= 28;
    }
    // ~keep 扣除 Composer 左右内边距与 FacetSurface 竖条/内边距后，留出安全余量保证单行不折行。
    return Math.max(16, cols - 12);
  };
  const hintPlan = () => {
    const altEnter = shortcutLabel("alt+enter");
    const newline = `${shortcutLabel("shift+enter")}/${shortcutLabel("ctrl+j")}`;
    const altEdit = shortcutLabel("alt+e");
    const escape = shortcutLabel("escape");
    const enter = isRunning() ? "Enter 插队" : "Enter 发送";
    const full = `${enter} · ${altEnter} ${
      isRunning() ? "排队" : "加入队列"
    } · ${newline} 换行 · ${altEdit} 编辑`;
    const compact = `${enter} · ${altEnter} 排队 · ${newline} 换行 · ${altEdit} 编辑`;
    const narrow = `${enter} · ${altEnter} 排队 · ${shortcutLabel("ctrl+j")} 换行`;
    const minimal = `${enter} · ${altEnter} 排队`;
    const fullEsc = `${escape} 清草稿/取消`;
    const compactEsc = `${escape} 取消`;
    const candidates = [
      { left: full, right: fullEsc },
      { left: compact, right: compactEsc },
      { left: narrow, right: compactEsc },
      { left: minimal, right: compactEsc },
      { left: minimal, right: "" },
    ];
    const budget = hintBudgetCols();
    return (
      candidates.find((candidate) => {
        const gap = candidate.right.length > 0 ? 2 : 0;
        return textColumns(candidate.left) + gap + textColumns(candidate.right) <= budget;
      }) ?? candidates[candidates.length - 1]
    );
  };

  return (
    <If when={!props.store.isReadOnly()}>
      {() => (
        <View testID={COMPOSER_IDS.root} class="gap-1 px-3 pb-1">
          <If when={queuePaused() && queue().length > 0}>
            {() => (
              <FacetSurface tone="warning" elevation="well" testID={COMPOSER_IDS.followupPaused}>
                <View class="flex-row items-center justify-between gap-2">
                  <View class="flex-row items-center gap-1.5">
                    <Icon name="paused" tone="warning" size="xs" />
                    <Text class="select-none text-xs font-semibold text-warning">
                      {`自动出队已暂停（本轮曾取消 · 剩余 ${queue().length} 条）`}
                    </Text>
                  </View>
                  <Button
                    testID={COMPOSER_IDS.followupResume}
                    label="恢复出队"
                    variant="primary"
                    size="sm"
                    onPress={() => {
                      void props.store.resumeFollowUpQueue(threadId());
                    }}
                  />
                </View>
              </FacetSurface>
            )}
          </If>

          <If when={queue().length > 0}>
            {() => (
              <View testID={COMPOSER_IDS.followupQueue} class="gap-1">
                <Each of={queue()} key={(item) => item.id}>
                  {(item, index) => (
                    <View
                      testID={COMPOSER_IDS.followupItem(item().id)}
                      class="flex-row items-center justify-between gap-2 rounded-(--radius) bg-card px-2 py-1"
                    >
                      <View class="flex-1 flex-row items-center gap-1.5">
                        <Text class="select-none text-xs font-semibold text-primary">
                          {`#${index() + 1} 排队`}
                        </Text>
                        <Text
                          class="select-text text-xs text-foreground"
                          style={{ numberOfLines: 1 }}
                        >
                          {item().content}
                        </Text>
                      </View>
                      <View class="flex-row items-center gap-1">
                        <Button
                          testID={COMPOSER_IDS.followupPromote(item().id)}
                          variant="ghost"
                          size="sm"
                          accessibilityLabel="立即插队"
                          onPress={() => {
                            void props.store.promoteFollowUp(threadId(), item().id);
                          }}
                        >
                          <View class="flex-row items-center gap-1">
                            <Icon name="promote" tone="primary" size="xs" />
                            <Text class="select-none text-xs text-primary">插队</Text>
                          </View>
                        </Button>
                        <Button
                          testID={COMPOSER_IDS.followupEdit(item().id)}
                          variant="ghost"
                          size="sm"
                          accessibilityLabel="编辑"
                          onPress={() => editQueuedItem(item())}
                        >
                          <View class="flex-row items-center gap-1">
                            <Icon name="edit" tone="neutral" size="xs" />
                            <Text class="select-none text-xs text-foreground">编辑</Text>
                          </View>
                        </Button>
                        <Button
                          testID={COMPOSER_IDS.followupRemove(item().id)}
                          variant="ghost"
                          size="sm"
                          accessibilityLabel="删除"
                          onPress={() => {
                            props.store.removeFollowUp(threadId(), item().id);
                          }}
                        >
                          <View class="flex-row items-center gap-1">
                            <Icon name="error" tone="danger" size="xs" />
                            <Text class="select-none text-xs text-destructive">删除</Text>
                          </View>
                        </Button>
                      </View>
                    </View>
                  )}
                </Each>
              </View>
            )}
          </If>

          <If when={props.store.nav().overlay === "completion" && completionRows().length > 0}>
            {() => (
              <View
                testID={COMPOSER_IDS.completion}
                class="gap-0.5 rounded-(--radius) bg-popover p-1"
              >
                <View class="flex-row items-center justify-between px-1">
                  <Text class="select-none text-xs text-muted-foreground">
                    补全候选 · /命令 · @文件 · $技能
                  </Text>
                  <Text class="select-none text-xs text-muted-foreground">
                    ↑↓ 选择 · Tab/Enter 采纳 · Esc 关闭
                  </Text>
                </View>
                <Each of={completionRows()} key={(row) => row.key}>
                  {(row, index) => (
                    <Button
                      testID={COMPOSER_IDS.completionItem(row().key)}
                      variant="ghost"
                      selected={completionIndex() === index()}
                      class={`w-full flex-row items-center justify-between rounded-(--radius) px-2 py-1 selected:bg-accent selected:font-semibold ${
                        completionIndex() === index() ? "bg-accent font-semibold" : ""
                      }`}
                      accessibilityLabel={`${row().label} ${row().description}`}
                      onPress={() => {
                        completionIndex.set(index());
                        acceptSelection();
                      }}
                    >
                      <View class="flex-row items-center gap-1.5">
                        <Icon
                          name={completionIcon(row().tone)}
                          tone={row().tone}
                          size="xs"
                        />
                        <Text
                          class={`select-none text-xs font-semibold ${TONE_CLASSES[row().tone].text}`}
                        >
                          {row().label}
                        </Text>
                        <Text
                          class="select-none text-xs text-muted-foreground"
                          style={{ numberOfLines: 1 }}
                        >
                          {row().description}
                        </Text>
                      </View>
                      <Text class="select-none text-xs text-muted-foreground">
                        {completionKindLabel(row().tone)}
                      </Text>
                    </Button>
                  )}
                </Each>
              </View>
            )}
          </If>

          <FacetSurface tone="primary" elevation="well">
            <If
              when={
                props.store.composerPasteChips().length > 0 ||
                props.store.composerAttachments().length > 0
              }
            >
              {() => (
                <View testID={COMPOSER_IDS.chips} class="flex-row flex-wrap items-center gap-1.5">
                  <Each
                    of={props.store.composerPasteChips()}
                    key={(chip) => chip.id}
                  >
                    {(chip) => (
                      <View class="gap-1">
                        <View class="flex-row items-center gap-1 rounded-(--radius) bg-card px-1.5 py-0.5">
                          <Button
                            testID={COMPOSER_IDS.pasteChipToggle(chip().id)}
                            variant="ghost"
                            size="sm"
                            accessibilityLabel={`粘贴文本 ${chip().lines} 行`}
                            onPress={() => props.store.toggleComposerPasteChip(chip().id)}
                          >
                            <View class="flex-row items-center gap-1">
                              <Icon
                                name={chip().expanded ? "expanded" : "collapsed"}
                                tone="primary"
                                size="xs"
                              />
                              <Text class="select-none text-xs text-foreground">
                                {`粘贴文本 · ${chip().lines} 行`}
                              </Text>
                            </View>
                          </Button>
                          <Button
                            testID={COMPOSER_IDS.pasteChipRemove(chip().id)}
                            variant="ghost"
                            size="sm"
                            accessibilityLabel="移除粘贴文本"
                            onPress={() => props.store.removeComposerPasteChip(chip().id)}
                          >
                            <Icon name="error" tone="neutral" size="xs" />
                          </Button>
                        </View>
                        <If when={chip().expanded}>
                          {() => (
                            <Text
                              class="select-text text-xs text-muted-foreground"
                              style={{ numberOfLines: 6 }}
                            >
                              {chip().text}
                            </Text>
                          )}
                        </If>
                      </View>
                    )}
                  </Each>
                  <Each
                    of={props.store.composerAttachments()}
                    key={(ref) => ref.blake3}
                  >
                    {(ref) => (
                      <View class="flex-row items-center gap-1 rounded-(--radius) bg-card px-1.5 py-0.5">
                        <Icon name="file" tone="success" size="xs" />
                        <Text class="select-none text-xs text-success">
                          {`${ref().content_type} · ${formatByteSize(ref().byte_len)}`}
                        </Text>
                        <Button
                          testID={COMPOSER_IDS.attachmentRemove(ref().blake3)}
                          variant="ghost"
                          size="sm"
                          accessibilityLabel="移除附件"
                          onPress={() => props.store.removeComposerAttachment(ref().blake3)}
                        >
                          <Icon name="error" tone="neutral" size="xs" />
                        </Button>
                      </View>
                    )}
                  </Each>
                </View>
              )}
            </If>

            <View class="flex-row items-start gap-2">
              <Icon
                testID={COMPOSER_IDS.prompt}
                name="prompt"
                tone="primary"
                size="sm"
              />
              <Input
                testID={COMPOSER_IDS.input}
                class="flex-1"
                multiline
                borderless
                placeholderClass="placeholder:text-foreground/70"
                placeholder={
                  isRunning()
                    ? `运行中：Enter 插队 · ${shortcutLabel("alt+enter")} 排队`
                    : "继续输入…（/ 命令 · @ 文件 · $ 技能）"
                }
                value={props.store.composerDraft()}
                submitBehavior="submit"
                pasteBehavior="report"
                focusRequest={props.store.composerFocusRequest}
                onChange={({ value }) => {
                  historyIndex.set(-1);
                  props.store.setComposerDraft(value);
                }}
                onSubmit={({ text }) => handleSubmit(text)}
                onPaste={handlePaste}
                onSelectionChange={({ start, end }) => {
                  selectionStart.set(start);
                  selectionEnd.set(end);
                }}
              />
            </View>

            <View class="flex-row items-center justify-between gap-2">
              <Text
                class="select-none text-xs text-muted-foreground"
                style={{ numberOfLines: 1 }}
              >
                {hintPlan().left}
              </Text>
              <If when={hintPlan().right.length > 0}>
                {() => (
                  <Text
                    class="select-none text-xs text-muted-foreground"
                    style={{ numberOfLines: 1 }}
                  >
                    {hintPlan().right}
                  </Text>
                )}
              </If>
            </View>
          </FacetSurface>
        </View>
      )}
    </If>
  );
}
