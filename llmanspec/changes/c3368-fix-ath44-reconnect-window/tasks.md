## 1. 窗口常量

- [ ] 1.1 `steps_server.rs` 新增 `RECONNECT_WINDOW`（10s），替换 Up 等待的硬编码 3s。
- [ ] 1.2 失败断言信息附带当前 `link_health`。

## 2. 验证

- [ ] 2.1 本地重复跑 ath44 真重连测试（单跑 + 并发）全绿。
- [ ] 2.2 `llman-sdd validate --all --check` 全绿。
- [ ] 2.3 `just qa` 全绿。

## 3. 收口

- [ ] 3.1 提交实现并 `llman-sdd change archive`。
