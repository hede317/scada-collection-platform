# rust-scada

面向海外工厂 / 园区的**轻量 SCADA 边缘网关 + Web 监控**。

它是对 GitHub 上 [agentthink/forge-scada](https://github.com/agentthink/forge-scada)（本质是 .NET 项目 ZeroUI 的发行镜像）的**选择性 Rust 复刻**：不照抄它的 WinForms/WPF 桌面控件库，而是复刻真正适合现场交付的「多协议采集 → Tag → 报警 → 历史 → Web 大屏 / MQTT / Webhook」全链路，单二进制、离线可跑。

## 内置场景

| 场景 | 配置 | 说明 |
| --- | --- | --- |
| 水处理站 | `configs/water.toml` | 液位、流量、压力、泵组、水质 |
| 光伏储能 + 柴发微电网 | `configs/pv-microgrid.toml` | 光伏、电池 SOC、PCS、柴发、并网、负载 |
| 智慧大棚 | `configs/greenhouse.toml` | 温湿度、CO₂、光照、土壤、水肥、风机 |
| 制造产线 | `configs/factory.toml` | 总进线、空压站、产线速度、振动、OEE、不良率 |

每个场景的 `[tags.sim]` 参数驱动内置模拟器，`--demo` 一条命令即可看到完整运行效果。

## 特性

- **多协议采集**
  - Modbus TCP（FC3/FC4，只读；U16/I16/U32/F32 + scale/offset）
  - OPC UA（匿名 + SecurityPolicy::None，按 NodeId 读取）
  - Siemens S7（S7comm，DB 块读取，按字节解析）
- **多设备**：每台设备独立采集任务，单设备故障不影响其他设备
- **Tag 引擎**：实时值 + 质量码 + 时间戳，通信中断按设备置 Bad
- **报警引擎**：ISA-18.2 简化状态机（延时确认、回差死区、确认/恢复）
- **历史存储**
  - 边缘：SQLite WAL（单文件、零依赖）
  - 中心：PostgreSQL（自动尝试 TimescaleDB hypertable，无扩展时退化为普通表）
  - 保留期自动清理
- **Web 监控**：原生 JS 单页，SVG 多场景工艺画面 + Canvas 实时趋势 + 报警面板，无 CDN、无构建
- **JetLinks MQTT 上报**：按 `/{product_id}/{device_id}/properties/report` 推送 `{"properties": {...}}`
- **报警 Webhook**：支持 `generic`（Windmill 等任意 HTTP）和 `feishu`（飞书机器人）
- **单二进制部署**：前端资源编译进二进制，可交叉编译 Linux/ARM（树莓派、工控机）

## 快速开始

```bash
# 1. 水处理站（内置模拟器）
cargo run -p scada-server -- --demo

# 2. 光伏储能 + 柴发微电网
cargo run -p scada-server -- --demo --config configs/pv-microgrid.toml

# 3. 智慧大棚
cargo run -p scada-server -- --demo --config configs/greenhouse.toml

# 4. 制造产线
cargo run -p scada-server -- --demo --config configs/factory.toml

# 浏览器打开 http://127.0.0.1:8080
```

接入真实设备：

```bash
cp configs/pv-microgrid.toml config.toml   # 按现场修改
cargo run --release -p scada-server -- --config config.toml
```

## 架构

```text
PLC / 逆变器 / BMS / PCS / 传感器
   │  Modbus TCP · OPC UA · Siemens S7（全部只读）
   ▼
┌─────────────────────────────────────────────────────┐
│ scada-server（单二进制，tokio 异步）                  │
│   adapters     Modbus / OPC UA / S7 协议适配器        │
│   collector    每设备独立采集任务 + 断线重连          │
│   tag_engine   实时点位表（值/质量/时间戳）            │
│   alarm        报警状态机（延时/死区/确认）            │
│   store        SQLite / PostgreSQL + TimescaleDB      │
│   api          HTTP + WebSocket + 内嵌 Web 大屏        │
│   jetlinks     MQTT 上报（JetLinks 设备接入协议）      │
│   notifier     报警 Webhook（Windmill / 飞书 / CMMS）   │
│   simulator    内置 Modbus TCP 从站（--demo）          │
└─────────────────────────────────────────────────────┘
   │ WebSocket / HTTP                │ MQTT / HTTP
   ▼                                 ▼
Web 大屏（4 套场景工艺图）        JetLinks / Windmill / 飞书 / CMMS
```

目录：

```text
rust-scada/
├── crates/
│   ├── scada-core/              # 模型、Tag 引擎、报警引擎、SQLite Historian
│   └── scada-server/
│       ├── src/adapters/        # Modbus / OPC UA / S7
│       ├── src/store.rs         # SQLite / PostgreSQL 历史存储
│       ├── src/jetlinks.rs      # JetLinks MQTT 上报
│       ├── src/notifier.rs      # Webhook 通知
│       ├── src/simulator.rs     # 场景模拟器（[tags.sim] 驱动）
│       └── web/                 # index.html / style.css / app.js
├── configs/                     # 4 个场景配置
├── docs/
│   ├── ARCHITECTURE.md          # 架构与扩展设计
│   ├── SCENARIOS.md             # 场景配置说明
│   ├── AUDIT-CHECKLIST.md       # 审计要点
│   └── IMPLEMENTATION-REPORT.md
└── issues/                      # 完成记录与待办
```

## 配置要点

### 设备与点位

```toml
[[devices]]
id = "pv_site"
name = "光储柴微网网关"
protocol = "modbus_tcp"       # modbus_tcp / opcua / s7
host = "192.168.1.10"
port = 502
unit_id = 1

[[tags]]
id = "pv_power"
name = "光伏发电功率"
unit = "kW"
register = 0                  # 0 基址，不是 40001
data_type = "u16"             # u16 / i16 / u32 / f32
scale = 0.1
decimals = 1
device_id = "pv_site"
group = "光伏"
```

OPC UA 点位用 `node_id`：

```toml
[[tags]]
id = "pcs_power"
name = "PCS 功率"
unit = "kW"
data_type = "f32"
scale = 1.0
decimals = 1
device_id = "pv_site"
node_id = "ns=2;s=Channel1.Device1.PCS_Power"
```

S7 点位用 `[tags.s7]`：

```toml
[[tags]]
id = "motor_temp"
name = "电机温度"
unit = "°C"
data_type = "i16"
scale = 0.1
decimals = 1
device_id = "factory_plc"
[tags.s7]
db = 100
offset = 12
```

### PostgreSQL / TimescaleDB

```toml
[historian]
backend = "postgres"
url = "postgres://scada:scada@127.0.0.1:5432/scada"
sample_interval_ms = 1000
retention_days = 30
```

启动时会自动建表并尝试 `CREATE EXTENSION timescaledb` + `create_hypertable`；
没有 TimescaleDB 扩展时自动退化为普通 PostgreSQL 表，不影响功能。

### JetLinks MQTT 上报

```toml
[jetlinks]
enabled = true
host = "127.0.0.1"
port = 1883
client_id = "rust-scada-pv-01"
product_id = "your-product-id"
device_id = "your-device-id"
publish_interval_ms = 5000
topic = "/{product_id}/{device_id}/properties/report"
```

报文格式：`{"properties": {"pv_power": 442.5, "battery_soc": 64.6, ...}}`

### 敏感配置环境变量注入

生产部署时可通过环境变量覆盖配置中的敏感字段，避免明文密码入库：

- `SCADA_HISTORIAN_URL`：覆盖 `[historian].url`
- `SCADA_JETLINKS_USERNAME`：覆盖 `[jetlinks].username`
- `SCADA_JETLINKS_PASSWORD`：覆盖 `[jetlinks].password`

### Webhook 报警推送

```toml
[[webhooks]]
name = "windmill"
url = "http://127.0.0.1:8000/webhook/scada"
kind = "generic"
enabled = true
min_level = "warning"

[[webhooks]]
name = "feishu"
url = "https://open.feishu.cn/open-apis/bot/v2/hook/xxx"
kind = "feishu"
enabled = true
min_level = "critical"
```

## API

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| GET | `/api/health` | 健康检查（含历史后端、场景） |
| GET | `/api/snapshot` | 全量快照（站点 + 点位 + 报警 + 设备 + 统计） |
| GET | `/api/tags` | 当前点位值 |
| GET | `/api/devices` | 设备在线状态 |
| GET | `/api/alarms` | 报警快照 |
| POST | `/api/alarms/{id}/ack` | 确认报警 |
| GET | `/api/history/{tag_id}?from=&to=&limit=` | 历史序列 |
| GET | `/api/alarm-events` | 最近 100 条报警事件 |
| WS | `/ws` | 每秒推送快照；可发送 `{"action":"ack","id":"..."}` |

## 测试

```bash
cargo test --workspace

# PostgreSQL 集成测试（需要本地 PG，先建 scada_test 库）
TEST_DATABASE_URL=postgres://hedeyou@127.0.0.1:5432/scada_test \
  cargo test -p scada-server pg_historian_roundtrip -- --nocapture
```

覆盖：Modbus 解码与窗口切分、S7 字节解码、Tag 引擎按设备隔离、报警延时/死区/确认/恢复待确认/低限/坏质量、SQLite 历史读写与清理、PostgreSQL 落库/查询/清理、全场景配置文件解析与一致性校验、敏感字段环境变量覆盖、单设备点位归一化、F32 模拟器编码。

## 已知限制

1. OPC UA / S7 已完成代码适配与编译验证，但需要现场真实 PLC/OPC UA Server 做联调；本仓库的演示模式只模拟 Modbus TCP。
2. OPC UA 当前使用匿名 + SecurityPolicy::None；需要用户名/证书时在 `DeviceConfig` 扩展。
3. S7 当前每轮询新建连接，现场稳定后可改常连接。
4. PostgreSQL 当前使用 NoTls；跨公网部署请加 TLS 或走内网/VPN。
5. 无用户认证/权限；上公网前必须加反向代理认证。
6. 前端为固定 4 套场景模板，尚未支持拖拽组态。

## 路线图

- **P2**：Web 拖拽组态编辑器 + 工业图元库；多站点汇总；MQTT 订阅采集；报警历史页面
- **P3**：用户权限与审计日志（21 CFR Part 11 方向）；冗余/热备；报表导出

## License

MIT。