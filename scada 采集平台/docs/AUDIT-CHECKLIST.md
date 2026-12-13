# rust-scada 审计检查清单

> 用途：交付前/审计前逐项核对。审计重点是「安全边界、数据可信、配置可追溯、部署可复现」。

## 1. 安全边界（必须全部满足）

- [ ] **只读协议层**：Modbus 客户端仅实现 FC3/FC4（读保持/输入寄存器）；代码中不存在 FC5/6/15/16 写操作。
- [ ] **S7 只读**：仅调用 `ag_read`，不调用 `ag_write`。
- [ ] **OPC UA 只读**：仅 `Session::read`，不调用 `write`/`call`。
- [ ] **无控制 API**：HTTP/WebSocket 接口没有下发 PLC 写指令的端点。
- [ ] **AI 边界**：如接入 AI/Agent，只能通过 `/api/snapshot`、`/api/history`、`/api/alarms` 读取数据；禁止在 Agent 侧实现写控制。
- [ ] **网络隔离**：边缘网关部署在 OT 网络，Web/MQTT/Webhook 走单独管理口或防火墙策略。

## 2. 数据可信

- [ ] 通信中断时，故障设备的点位质量码自动置 `BAD`，不会把旧值当实时值。
- [ ] 每个点位带 `ts` 时间戳与 `quality` 质量码。
- [ ] 报警具备延时（`delay_ms`）与回差（`deadband`），避免抖动误报。
- [ ] 报警状态机符合 ISA-18.2 简化流程：ActiveUnacked → ActiveAcked / ClearedUnacked。
- [ ] 历史样本只写入 `GOOD` 质量的数据。
- [ ] SQLite 使用 WAL；PostgreSQL 使用事务批量写入。

## 3. 可追溯

- [ ] `alarm_events` 表记录每次报警的 alarm_id / tag_id / level / message / value / state / ts。
- [ ] 所有采集/报警/Webhook 失败都有 `tracing` 日志。
- [ ] JetLinks MQTT 上报使用 QoS 1（至少一次）。
- [ ] Webhook 推送带 `source=rust-scada`、`type=alarm` 与完整事件 JSON。
- [ ] 配置文件纳入版本管理；现场变更记录在 `issues/`。

## 4. 配置审计

- [ ] `configs/*.toml` 中每个 `[[tags]]` 都有明确的 `unit`、`scale`、`decimals`（多设备场景显式写 `device_id`）。
- [ ] 每条 `[[alarms]]` 的 `tag_id` 都存在于 `[[tags]]`，且所有 `tag.device_id` 都存在于 `[[devices]]`（启动时 `Config::validate` + `cargo test` 均已校验）。
- [ ] 单设备场景允许省略 `device_id`（自动归一化）；多设备场景必须显式写 `device_id`。
- [ ] 配置文件不包含明文密码/Token；PostgreSQL URL 与 JetLinks 账密支持通过环境变量 `SCADA_HISTORIAN_URL`、`SCADA_JETLINKS_USERNAME`、`SCADA_JETLINKS_PASSWORD` 注入。
- [ ] `--demo` 仅用于演示；生产启动不带 `--demo`。

## 5. 部署与运维

- [ ] release 单二进制构建成功：`cargo build --release -p scada-server`
- [ ] 二进制可交叉编译到现场架构（如 `aarch64-unknown-linux-gnu`）
- [ ] 数据目录（SQLite 文件或 PostgreSQL）有备份策略
- [ ] 历史保留期 `retention_days` 按客户要求设置
- [ ] 服务进程有守护（systemd/supervisor），异常退出自动拉起
- [ ] Web 端口仅对内网/反代开放；公网必须加认证
- [ ] `/api/health` 纳入监控（含 historian backend 与 scenario）

## 6. 测试证据

| 项目 | 命令 | 结果 |
| --- | --- | --- |
| 单元测试 | `cargo test --workspace` | 39 个测试通过（2026-12-13） |
| PostgreSQL 集成 | `TEST_DATABASE_URL=postgres://hedeyou@127.0.0.1:5432/scada_test cargo test -p scada-server pg_historian_roundtrip -- --nocapture` | 通过 |
| 光伏储能场景 | `cargo run -p scada-server -- --demo --config configs/pv-microgrid.toml` | 14 点位 GOOD、报警触发、MQTT/Webhook 收到 |
| 智慧大棚场景 | `cargo run -p scada-server -- --demo --config configs/greenhouse.toml` | 12 点位 GOOD |
| 水处理场景 | `cargo run -p scada-server -- --demo` | 12 点位 GOOD、电机温度报警 |
| 前端 | `node --check crates/scada-server/web/app.js` + ego-browser 截图 | 通过 |

## 7. 待现场验证（审计时标注）

- [ ] OPC UA 对接现场 OPC UA Server（匿名/None 安全策略）
- [ ] Siemens S7 对接现场 S7-1200/1500（rack/slot 与 DB 地址）
- [ ] JetLinks MQTT 使用真实 product_id/device_id 与平台侧物模型字段核对
- [ ] 飞书机器人 Webhook 实际渠道验证
- [ ] 现场网络延时、断网恢复、历史补传策略验证
- [ ] PostgreSQL/TimescaleDB 在客户环境的扩展权限确认

## 8. 审计结论模板

```text
审计日期：
审计人：
版本：rust-scada v0.1.0
范围：采集 / Tag / 报警 / 历史 / Web / MQTT / Webhook
结论：□ 通过  □ 有条件通过（见待办）  □ 不通过
遗留问题：
```