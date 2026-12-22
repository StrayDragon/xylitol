// ~keep
// 入口：nsh.json 的默认 entry。TUI 与 Web 都从这里 mount 同一棵 TSX。

import { mount } from "nsh";
import { App } from "./src/App";

mount(App);
