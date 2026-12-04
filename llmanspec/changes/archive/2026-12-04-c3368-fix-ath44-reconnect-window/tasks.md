## 1. 窗口常量

- [x] 1.1 `steps_server.rs` 新增 `RECONNECT_WINDOW`（10s），替换 Up 等待的硬编码 3s。
- [x] 1.2 失败断言信息附带当前 `link_health`。

## 2. 验证

- [x] 2.1 本地重复跑 ath44 真重连测试：单跑 10 次 + 并发 8×3 全绿；3s 旧窗口在同等并发下同样全绿（本地压力不足以复现 CI 负载）。
- [x] 2.2 `llman-sdd validate --all --check` 61/61 全绿。
- [x] 2.3 `just qa` 全绿（4105 tests / 61 validate items）。

## 3. 收口

- [x] 3.1 提交实现并 `llman-sdd change archive`。
