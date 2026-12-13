# 2026-12-13 · rust-scada MVP 交付记录

**状态**：已完成（A 档 MVP）
**项目路径**：`~/AccioWork/rust-scada`
**详细报告**：`docs/IMPLEMENTATION-REPORT.md`

## 完成内容

- [x] Rust workspace：`scada-core` + `scada-server`
- [x] Modbus TCP 只读采集（FC3/FC4，U16/I16/U32/F32，scale/offset）
- [x] Tag 引擎（值/质量码/时间戳）
- [x] ISA-18.2 简化报警引擎（延时/死区/确认/恢复）
- [x] SQLite WAL Historian（样本 + 报警事件 + 保留期清理）
- [x] Axum REST + WebSocket 实时推送
- [x] Web 大屏：SVG 工艺流程 + Canvas 趋势 + 报警面板
- [x] 内置 Modbus TCP 模拟器（`--demo` 一条命令跑通）
- [x] 配置样例 `config.example.toml`
- [x] 16 个单元测试全部通过

## 验证结果

1. `cargo test --workspace`：16 passed
2. 演示模式：12 点位、6 报警加载成功，Modbus 连接成功
3. 启动约 5 秒后 `motor_temp_high` 报警触发（critical）
4. API：`/api/health`、`/api/snapshot`、`/api/history/tank_level`、`/api/alarm-events` 全部正常
5. WebSocket：每秒推送 snapshot（12 tags / 1 alarm）
6. SQLite：`data/scada.db` + WAL 落盘，samples 表持续写入
7. UI 截图：`docs/ui-screenshot.png`、`docs/ui-trend.png`

## 待办

### P1
- [ ] OPC UA / Siemens S7 / MQTT 采集适配
- [ ] Webhook 告警推送（Windmill / 飞书多维表格 / CMMS）
- [ ] 报警历史页面
- [ ] 前端登录/访问控制

### P2
- [ ] Web 拖拽组态编辑器 + 工业图元库
- [ ] 多站点管理
- [ ] TimescaleDB / TDengine 历史后端

### P3
- [ ] 用户权限与审计日志（21 CFR Part 11 方向）
- [ ] 冗余/热备、报表导出

## 运行方式

```bash
cd ~/AccioWork/rust-scada
cargo run -p scada-server -- --demo          # 演示模式，http://127.0.0.1:8080
cargo run --release -p scada-server -- --config config.toml   # 生产
```