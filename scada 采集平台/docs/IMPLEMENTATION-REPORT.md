# rust-scada MVP 完成报告

- 日期：2026-12-13
- 范围：A 档 MVP（Rust 边缘网关 + Web 监控大屏）
- 目标：跑通 Modbus 模拟器 → 采集 → SQLite → WebSocket → 页面全链路

## 一、已完成

1. **工程骨架**：Cargo workspace，`scada-core` + `scada-server` 两个 crate
2. **核心引擎**
   - Tag 引擎：实时值/质量码/时间戳；通信中断全部置 Bad
   - 报警引擎：ISA-18.2 简化状态机（延时、死区、确认、恢复）
   - Historian：SQLite WAL，样本表 + 报警事件表 + 索引
3. **采集链路**
   - 自研 Modbus TCP 客户端（FC3/FC4，仅读）
   - 寄存器窗口计算与 U16/I16/U32/F32 解码、scale/offset
   - 断线重连、失败置 Bad
4. **内置 Modbus TCP 模拟器**
   - 13 个保持寄存器，500ms 更新
   - 水处理站工艺数据（液位、流量、压力、泵电流/转速、电机温度、pH、电导率）
5. **Web 服务**
   - Axum REST：health / snapshot / tags / alarms / ack / history / alarm-events
   - WebSocket：1s 快照推送，支持 ack 指令
   - 内嵌前端：SVG 工艺流程 + Canvas 实时趋势 + 报警面板 + KPI
6. **配置**
   - `config.example.toml` 完整样例（12 点位 / 6 报警）
   - 无配置文件时自动使用内置演示配置
7. **文档**
   - `README.md`：快速开始、API、配置、与 ForgeSCADA 的取舍
   - `docs/ARCHITECTURE.md`：模块、数据流、扩展点、已知限制

## 二、验证记录

1. `cargo test --workspace`：MVP 阶段 16 个测试全部通过（P1 当前为 39 个，见 `issues/2026-12-13-rust-scada-p1.md`）
   - scada-core：14 个（Tag 解码 4、Tag 引擎 2、报警 5、Historian 3）
   - scada-server：2 个（寄存器窗口）
2. 演示模式启动：`cargo run -p scada-server -- --demo --port 8088`
   - 日志：12 点位、6 报警加载成功；Modbus TCP 连接成功
   - 启动约 5 秒后 `motor_temp_high` 报警触发（critical / ACTIVATED）
3. API 验证
   - `GET /api/health` → `{"status":"ok","service":"rust-scada","version":"0.1.0"}`
   - `GET /api/snapshot` → 12 点位全部 GOOD，1 条活跃报警
   - `GET /api/history/tank_level` → 返回按时间排序的样本
   - `GET /api/alarm-events` → 返回 ACTIVATED 事件
4. 静态资源与 WebSocket
   - `/`、`/assets/app.js`、`/assets/style.css` 均 HTTP 200
   - `/ws` 连续收到 snapshot 消息（12 tags / 1 alarm）
5. SQLite 落盘
   - `data/scada.db` + WAL 文件生成
   - `samples` 表按 tag 分组有持续数据
6. UI 视觉验证（ego-browser）
   - 页面标题、站点名、KPI、报警列表、12 个趋势 tab 正常
   - 截图：`docs/ui-screenshot.png`、`docs/ui-trend.png`
   - 趋势图显示电机温度曲线与 75°C 阈值线

## 三、遗留项（下一步）

1. **P1**
   - OPC UA / Siemens S7 / MQTT 采集适配
   - Webhook 告警推送（Windmill / 飞书多维表格 / CMMS）
   - 报警历史页面（`/api/alarm-events` 已有数据）
   - 保留期清理任务
2. **P2**
   - Web 拖拽组态编辑器 + 工业图元库
   - 多站点管理与远程汇总
   - TimescaleDB / TDengine 历史后端
3. **P3**
   - 用户权限、审计日志（21 CFR Part 11 方向）
   - 冗余/热备、报表导出

## 四、运维提示

1. 演示：`cargo run -p scada-server -- --demo`
2. 生产：`cargo run --release -p scada-server -- --config config.toml`
3. 交叉编译到 Linux ARM（示例）：
   ```bash
   rustup target add aarch64-unknown-linux-gnu
   cargo build --release --target aarch64-unknown-linux-gnu -p scada-server
   ```
4. SQLite 文件位于 `[historian].path`，备份该文件即可备份历史数据。