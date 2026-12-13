# rust-scada 架构设计

## 1. 设计目标

1. **只读安全**：Modbus 客户端只实现 FC3/FC4，S7 只调用 `ag_read`，OPC UA 只做 `read`——从代码结构上禁止网关向 PLC 写入。
2. **单二进制离线部署**：无 Node/npm 构建、无 CDN、无强制外部数据库；前端资源 `include_str!` 进二进制，适合巴基斯坦/孟加拉/非洲现场的老旧工控机、树莓派与国产 Linux。
3. **多协议、多设备**：Modbus TCP / OPC UA / Siemens S7 统一为 `ProtocolAdapter`，每台设备独立采集任务。
4. **存储可替换**：边缘用 SQLite（零依赖），中心用 PostgreSQL + TimescaleDB（多站点汇总）。
5. **可对接平台**：JetLinks MQTT 上报 + Webhook 报警推送，接 Windmill / 飞书 / Dify / CMMS。

## 2. 模块划分

### scada-core

| 模块 | 职责 | 关键类型 |
| --- | --- | --- |
| `model` | 共享数据模型：点位定义/值、质量码、S7 地址、模拟参数、报警规则/状态/事件 | `TagDef`、`TagValue`、`SimSpec`、`AlarmRule`、`AlarmSnapshot` |
| `tag_engine` | 实时点位表 | `TagEngine`：`update()` / `snapshot()` / `set_device_quality()` |
| `alarm` | ISA-18.2 简化报警状态机 | `AlarmEngine`：`evaluate()` / `ack()` |
| `historian` | SQLite WAL 历史库 | `Historian`：`append_samples()` / `query_history()` / `append_alarm_event()` |

### scada-server

| 模块 | 职责 |
| --- | --- |
| `config` | TOML 配置加载、设备/点位/报警/JetLinks/Webhook 解析、单设备点位归一化、内置水处理场景 |
| `adapters/modbus` | Modbus TCP 客户端 + `ModbusAdapter`（按寄存器区合并窗口） |
| `adapters/opcua` | OPC UA 客户端（匿名、SecurityPolicy::None、NodeId 读取） |
| `adapters/s7` | 西门子 S7 客户端（PG 连接、DB 块读取、大端字节解析） |
| `collector` | 每设备采集任务 + 全局报警评估/历史采样循环 |
| `store` | `HistorianStore` 枚举：SQLite / PostgreSQL（TimescaleDB 可选） |
| `jetlinks` | JetLinks MQTT 上报任务 |
| `notifier` | 报警 Webhook 通知（generic / feishu） |
| `simulator` | 内置 Modbus TCP 从站，按 `[tags.sim]` 生成数据 |
| `api` | Axum：静态页面、REST、WebSocket、报警确认 |
| `state` | `AppState`：配置、Tag 引擎、报警引擎、历史存储、通知器、设备状态 |
| `main` | 参数解析、组件装配、清理任务、启动 |

## 3. 数据流

```text
每设备独立 task：
  adapters.read(tags)  ── Modbus FC3/FC4 / OPC UA Read / S7 DB Read
        │
        ▼
  TagEngine.update(id, value, Good, ts)
        │
        ├── 全局 alarm loop（每 poll_interval）：
        │     AlarmEngine.evaluate(values, ts)
        │       ├─ 新事件 → HistorianStore.append_alarm_event()
        │       ├─ 新事件 → Notifier.notify() → Webhook
        │       └─ 快照 → API / WebSocket
        │
        ├── 历史采样（每 sample_interval）→ HistorianStore.append_samples()
        │
        └── JetLinks MQTT（每 publish_interval）→ JetLinks 平台
```

WebSocket 每个连接一个 1s interval，读取 `AppState` 组装快照推送；客户端断线自动 2s 重连。

## 4. 多协议适配

```rust
#[async_trait]
pub trait ProtocolAdapter: Send {
    async fn read(&mut self, tags: &[TagDef]) -> Result<Vec<(String, f64)>>;
    fn protocol_name(&self) -> &'static str;
}
```

- **Modbus TCP**：按 `kind`（holding/input）分组，组内把离散点位按 125 寄存器窗口上限自动切分合并读取；连接失败或超时后自动清理连接以便下轮重连。
- **OPC UA**：`opcua` 0.12，`ClientBuilder` + `ClientEndpoint` + `connect_to_endpoint_id`；`Session::read` 是同步阻塞调用，放入 `spawn_blocking`；支持 Boolean/整数/浮点/字符串数值；会话读取失败自动重置重连。
- **Siemens S7**：`s7` 0.1，`tcp::Options::new(host, rack, slot, Connection::PG)`，`ag_read(db, offset, size, buffer)`；按 `data_type` 大端解析；每次轮询新建连接（后续可改常连接）。

## 5. 历史存储

### SQLite（默认，边缘）

- 单文件 + WAL，零外部依赖
- 表：`samples(tag_id, ts, value, quality)`、`alarm_events(...)`
- 保留期清理任务每小时执行

### PostgreSQL + TimescaleDB（中心）

- `tokio-postgres` + NoTls（内网/VPN；公网需加 TLS）
- 启动时自动建表
- 尽力执行 `CREATE EXTENSION timescaledb` + `create_hypertable('samples','ts', chunk_time_interval => 86400000)`；失败则普通表继续工作

## 6. 报警状态机

```text
Normal ──条件持续 delay_ms──▶ ActiveUnacked ──操作员确认──▶ ActiveAcked
   ▲                                │                          │
   │                                └────越过回差恢复──────────┘
   │                                          ▼
   └──────────确认────────────── ClearedUnacked
```

- 质量码非 `Good` 时冻结报警状态并重置待确认延时，避免恢复通信后跳过延时误报
- 高限恢复条件：`value <= threshold - deadband`
- 低限恢复条件：`value >= threshold + deadband`
- 事件（ACTIVATED / CLEARED / ACKED）落历史库；ACTIVATED / CLEARED 推 Webhook

## 7. 场景系统

- `[site].scenario` 控制 Web UI 显示哪套 SVG 工艺画面：`water` / `pv_microgrid` / `greenhouse` / `factory`
- `[tags.sim]` 控制 `--demo` 模拟器的数据曲线：
  - `base`、`amplitude`、`period_s`、`phase`、`noise`
  - `min` / `max` 限制范围
- 模拟器将工程值反算为原始寄存器值，按 `data_type` 编码，支持任意新增场景

## 8. 线程/异步模型

- 单 Tokio 多线程运行时
- 每设备一个采集 task
- 全局报警/历史 loop 一个 task
- JetLinks MQTT 事件循环 + 发布 task
- `TagEngine` 内部 `std::sync::RwLock`（读写都很短，无跨 await 持锁）
- `AlarmEngine` 由 `std::sync::Mutex` 保护（evaluate/ack 都是同步快速操作）
- `HistorianStore`：SQLite 内部 `Mutex<Connection>` + `spawn_blocking`；PostgreSQL 使用 `deadpool-postgres` 连接池（默认 8 连接）

## 9. 与 ForgeSCADA/ZeroUI 的映射

| ForgeSCADA 概念 | rust-scada 对应 |
| --- | --- |
| `TagStorage` / `ZeroTagEngine` | `scada-core::tag_engine::TagEngine` |
| `SqliteHistorianEngine` | `scada-core::historian::Historian` |
| `AlarmEngine`（ISA-18.2） | `scada-core::alarm::AlarmEngine` |
| `ModbusTcpAdapter` / `SiemensS7Adapter` | `adapters::modbus` / `adapters::s7` |
| `ZeroRuntime` 7 周期调度 | Tokio tasks + intervals |
| `ZeroPlantMimicCanvas` / SCADA 控件 | Web SVG + Canvas（4 套场景） |
| `ZeroTripleBuffer` 无锁三缓冲 | 未实现；MVP 用快照克隆，点位少时足够 |

## 10. 已知限制

1. OPC UA / S7 需要现场真实设备联调；演示模式只模拟 Modbus TCP。
2. OPC UA 使用匿名 + SecurityPolicy::None；用户名/证书认证待扩展。
3. S7 使用常连接复用，并按 DB 块合并读取；OPC UA 的证书目录/PKI 仍使用 MVP 默认配置。
4. PostgreSQL 使用 NoTls，公网部署必须加 TLS/VPN。
5. 无用户认证/权限，上公网前必须加反向代理认证。
6. 前端为 4 套固定场景模板，尚未支持拖拽组态。