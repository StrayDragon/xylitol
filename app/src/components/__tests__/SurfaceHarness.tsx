// ~keep
// 测试夹具：挂载 App 并注入可计数的 frame.ticket 传输，用于验证 SurfaceCard 按需签发与刷新。

import { mount } from "nsh";
import { App } from "../../App";
import { createAppStore } from "../../store";
import { MemoryMockTransport } from "../../transport";
import type { FrameTicketResponse } from "../../protocol";

class SurfaceTestTransport extends MemoryMockTransport {
  frameTicketCalls = 0;

  async requestFrameTicket(
    _threadId: string,
    _surfaceId: string,
  ): Promise<FrameTicketResponse> {
    this.frameTicketCalls += 1;
    return {
      frame_url: `http://127.0.0.1:43120/frame?ticket=tk_${this.frameTicketCalls}`,
    };
  }
}

export function SurfaceHarness() {
  const store = createAppStore(new SurfaceTestTransport());
  return <App store={store} />;
}

mount(SurfaceHarness);
