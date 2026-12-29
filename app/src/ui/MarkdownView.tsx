// ~keep
// 受控 Markdown 视图：统一开启代码块一键复制与 surface-code 代码底色，Feature Views 不再直接触碰 nsh/base TextView。

import {
  TextView as BaseTextView,
  type MarkdownOptions,
  type TextViewClasses,
} from "nsh/base";

export interface UiMarkdownViewProps {
  testID?: string;
  markdown: string;
  options?: MarkdownOptions;
  streaming?: boolean;
  selectable?: boolean;
  classes?: TextViewClasses;
  class?: string;
  codeBlockActions?: boolean;
}

export function MarkdownView(props: UiMarkdownViewProps) {
  const options = (): MarkdownOptions | undefined =>
    props.options ?? (props.streaming ? { streaming: true } : undefined);
  return (
    <BaseTextView
      testID={props.testID}
      markdown={props.markdown}
      options={options()}
      selectable={props.selectable ?? true}
      codeBlockActions={
        props.codeBlockActions === false ? [] : [{ id: "copy" }]
      }
      classes={{
        codeBlock: "bg-surface-code",
        ...props.classes,
      }}
      class={props.class}
    />
  );
}
