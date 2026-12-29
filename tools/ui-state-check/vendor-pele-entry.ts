// ~keep
// pele 纯 JS SVG 唯一打包入口：基于 pele/core 注册 11 种核心图后导出同步渲染 API。

import { register } from "pele/core";
import classDiagram from "pele/diagrams/class";
import er from "pele/diagrams/er";
import flowchart from "pele/diagrams/flowchart";
import gantt from "pele/diagrams/gantt";
import gitGraph from "pele/diagrams/gitGraph";
import mindmap from "pele/diagrams/mindmap";
import pie from "pele/diagrams/pie";
import sequence from "pele/diagrams/sequence";
import state from "pele/diagrams/state";
import timeline from "pele/diagrams/timeline";
import xychart from "pele/diagrams/xychart";

register(
  flowchart,
  sequence,
  state,
  classDiagram,
  er,
  gantt,
  pie,
  mindmap,
  gitGraph,
  timeline,
  xychart,
);

export { detectType, parse, PeleError, register, render, supports } from "pele/core";
