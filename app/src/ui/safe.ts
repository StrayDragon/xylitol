// ~keep
// 统一事件回调隔离护栏：nsh ErrorBoundary 仅拦渲染期抛错，onPress/onSubmit/keymap 必须包一层 try/catch 避免击穿主 TUI 进程。

export type HandlerErrorSink = (message: string) => void;

function toErrorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

export function safeHandler<Args extends unknown[]>(
  fn: ((...args: Args) => void) | undefined,
  onError?: HandlerErrorSink,
): (...args: Args) => void {
  return (...args: Args) => {
    if (!fn) return;
    try {
      fn(...args);
    } catch (error) {
      onError?.(toErrorMessage(error));
    }
  };
}

export function safeAsyncHandler<Args extends unknown[]>(
  fn: ((...args: Args) => Promise<unknown> | void) | undefined,
  onError?: HandlerErrorSink,
): (...args: Args) => void {
  return (...args: Args) => {
    if (!fn) return;
    try {
      const result = fn(...args);
      if (result && typeof (result as Promise<unknown>).catch === "function") {
        void (result as Promise<unknown>).catch((error) => {
          onError?.(toErrorMessage(error));
        });
      }
    } catch (error) {
      onError?.(toErrorMessage(error));
    }
  };
}
