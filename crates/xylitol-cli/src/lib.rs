//! `xylitol` 单入口库模块：UDS 客户端、`nsh/host` 桥、守护进程 `serve`、同源 `web`、无头 `print`、MCP 能力矩阵与 Herdr 终端状态信号。

pub mod bridge;
pub mod client;
pub mod mcp_cmd;
pub mod print;
pub mod serve;
pub mod share;
pub mod term_status;
pub mod tui;
pub mod web;
