// ~keep
// 统一事件回调隔离护栏：nsh ErrorBoundary 仅拦渲染期抛错，onPress/onSubmit/keymap 必须包一层 try/catch 避免击穿主 TUI 进程。

export type HandlerErrorSink = (message: string) => void;

function toErrorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function reportError(onError: HandlerErrorSink | undefined, error: unknown): void {
  const message = toErrorMessage(error);
  if (onError) {
    onError(message);
    return;
  }
  if (typeof console !== "undefined" && typeof console.error === "function") {
    console.error("[ui] handler failed:", message);
  }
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
      reportError(onError, error);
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
          reportError(onError, error);
        });
      }
    } catch (error) {
      reportError(onError, error);
    }
  };
}
