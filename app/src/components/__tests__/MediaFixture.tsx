// ~keep
// 本地媒体附件夹具：用模拟项目文件列表提供 shot.png，验证 TUI 别名 @ 采纳/提交路径补齐 CAS 附件。

import { mount, View } from "nsh";
import { App } from "../../App";
import { createAppStore } from "../../store";
import { MemoryMockTransport } from "../../transport";
import type { AttachThreadResponse, ProjectFileEntry } from "../../protocol";

class MediaTransport extends MemoryMockTransport {
  async attachThread(
    projectRoot: string,
    sessionId?: string,
    threadId?: string,
  ): Promise<AttachThreadResponse> {
    const base = await super.attachThread(projectRoot, sessionId, threadId);
    return { ...base, pending_decisions: [] };
  }

  async listProjectFiles(): Promise<ProjectFileEntry[]> {
    return [{ path: "shot.png" }, { path: "notes.md" }];
  }
}

export const MEDIA_FIXTURE_IDS = {
  root: "media-fixture",
} as const;

const store = createAppStore(new MediaTransport());

mount(() => (
  <View testID={MEDIA_FIXTURE_IDS.root} class="flex-1">
    <App store={store} />
  </View>
));
