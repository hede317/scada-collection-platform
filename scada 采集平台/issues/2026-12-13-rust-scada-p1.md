# 2026-12-13 · rust-scada P1 交付记录

**状态**：已完成（P1：多协议 + PostgreSQL + JetLinks + Webhook + 多场景）
**项目路径**：`~/AccioWork/rust-scada`
**详细架构**：`docs/ARCHITECTURE.md`
**审计清单**：`docs/AUDIT-CHECKLIST.md`

## 完成内容

- [x] 历史存储可插拔：`HistorianStore`（SQLite / PostgreSQL）
- [x] PostgreSQL 集成：建表、索引、事务批量写、历史查询、报警事件、保留期清理
- [x] TimescaleDB 兼容：启动时尽力创建 hypertable，无扩展自动退化普通表
- [x] Modbus TCP 多设备采集（按设备独立 task，断线重连、质量码隔离）
- [x] OPC UA 采集适配器（opcua 0.12，NodeId 读取，匿名 + SecurityPolicy::None）
- [x] Siemens S7 采集适配器（s7 0.1，DB 块读取，大端字节解析）
- [x] JetLinks MQTT 上报（`/{product_id}/{device_id}/properties/report`，QoS 1）
- [x] 报警 Webhook（generic / 飞书两种格式，按级别过滤）
- [x] 4 套场景配置：水处理、光伏储能+柴发微电网、智慧大棚、制造产线
- [x] 模拟器改为 `[tags.sim]` 参数驱动，任意新增场景无需改代码
- [x] Web UI 多场景工艺图自动切换（water / pv_microgrid / greenhouse / factory）
- [x] 单设备配置自动把未声明 `device_id` 的点位归属到该设备
- [x] 文档：README、ARCHITECTURE、SCENARIOS、AUDIT-CHECKLIST

## 验证结果

1. `cargo test --workspace`：**33 个测试全部通过**
   - scada-core：19 个（Tag 解码、S7 字节解码、Tag 引擎按设备隔离、报警、SQLite Historian）
   - scada-server：14 个（Modbus 窗口、配置解析、场景文件解析、PG 集成、归一化）
2. PostgreSQL 集成测试：`pg_historian_roundtrip` 通过（写入/查询/count/purge/报警事件）
3. 光伏储能场景（SQLite）：
   - 14 点位全部 GOOD，设备在线
   - 报警激活并落库
   - MQTT 上报：mock broker 收到 `/product-test/device-test/properties/report` 与 `{"properties":{...}}`
   - Webhook：mock HTTP 收到完整报警事件 JSON
4. PostgreSQL 场景：
   - API `historian=postgres`
   - `samples` 表 112 条 / 14 个 tag
   - `alarm_events` 表有 ACTIVATED 记录
5. 智慧大棚场景：12 点位全部 GOOD
6. 前端：`node --check app.js` 通过；ego-browser 验证 PV 场景画面切换、数值绑定、报警列表、趋势标题；截图 `docs/ui-pv.png`

## 待办

### P2
- [ ] Web 拖拽组态编辑器 + 工业图元库
- [ ] 多站点汇总与远程管理
- [ ] MQTT 订阅采集（传感器/第三方平台数据接入）
- [ ] 报警历史页面（`/api/alarm-events` 已有数据）
- [ ] OPC UA 用户名/证书认证
- [ ] S7 常连接复用
- [ ] PostgreSQL TLS

### P3
- [ ] 用户权限与审计日志（21 CFR Part 11 方向）
- [ ] 冗余/热备
- [ ] 报表导出