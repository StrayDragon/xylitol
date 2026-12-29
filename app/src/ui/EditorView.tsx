// ~keep
// 受控编辑器原语薄壳：包裹 nsh/base Editor，显式高度 + flex-1 占行（nsh 0.11 无显式高度时不占行），统一 safeHandler。

import { platform } from "nsh";
import { Editor as BaseEditor, type EditorSearch } from "nsh/base";
import { safeHandler, type HandlerErrorSink } from "./safe";

export type { EditorSearch };

export interface UiEditorProps {
  value: string;
  language?: string;
  placeholder?: string;
  readonly?: boolean;
  autoFocus?: boolean;
  folding?: boolean;
  search?: EditorSearch | null;
  height?: number;
  testID?: string;
  class?: string;
  onChange?: (value: string) => void;
  onError?: HandlerErrorSink;
}

export function EditorView(props: UiEditorProps) {
  const isTerminal = platform.idiom === "terminal";
  const handleChange = safeHandler((event: { value: string }) => {
    props.onChange?.(event.value);
  }, props.onError);

  return (
    <BaseEditor
      testID={props.testID}
      value={props.value}
      language={props.language ?? "markdown"}
      placeholder={props.placeholder}
      readOnly={props.readonly}
      autoFocus={props.autoFocus}
      folding={props.folding ?? true}
      search={props.search ?? null}
      softWrap
      lineNumbers
      class={`flex-1 ${props.class ?? ""}`}
      style={
        props.height !== undefined
          ? { height: props.height }
          : isTerminal
            ? undefined
            : { minHeight: 240 }
      }
      onChange={handleChange}
    />
  );
}
