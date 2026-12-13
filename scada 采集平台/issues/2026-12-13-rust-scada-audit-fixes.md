# 2026-12-13 · 审计问题修复记录

对应审计报告 13 项建议。状态：**已修复 / 部分修复 / 保留待现场验证**。
验证命令：`cargo test --workspace`、`cargo clippy --workspace --all-targets -- -D warnings`、`node --check crates/scada-server/web/app.js`。

## P0（已修复）

1. **OPC UA scale/offset 未生效**：`opcua.rs` 保留每个点位的 `scale/offset`，读取后统一 `engineering_value()` 换算并过滤非有限值；新增 2 个单元测试。
2. **OPC UA 单点坏导致整设备 Fail**：单节点 `status.is_bad()` / 无法转数值时 `tracing::warn!` 后跳过，仅会话级 `Session::read` 错误才返回 `Err` 并重置 session；缺失点由 collector 置 Bad。
3. **Modbus 响应长度与配置校验**：
   - `modbus.rs` 增加 `validate_register_payload()`：`byte_count == quantity*2` 且 `pdu.len() == 2+byte_count`，覆盖截断/尾随脏字节。
   - `Config::validate()` 增加 `scale` 非零有限、`offset` 有限、`deadband >= 0`、`threshold` 有限、Modbus 寄存器越界/同设备同区重叠、OPC UA url/node_id、S7 db/offset 校验；新增 3 组单测。
4. **AlarmSnapshot NaN 与历史查询截断**：
   - `AlarmSnapshot.value` 改为 `Option<f64>`，未就绪时序列化为 `null` 而不是隐式 NaN→null。
   - SQLite/PostgreSQL `query_history` 均改为子查询 `ORDER BY ts DESC LIMIT ?` 后外层升序返回，保证返回时间窗内**最新** limit 条；新增单测。

## P1（已修复 / 部分）

5. **锁与存储并发**：
   - SQLite Historian 分支改为 `spawn_blocking`，避免 WAL checkpoint / 大批量 DELETE 阻塞 Tokio worker。
   - PostgreSQL 改为 `deadpool-postgres` 连接池（默认 8 连接），样本写入改为 `UNNEST` 单条批量 upsert，减少 N 次 RTT；不再使用单连接 Mutex。
   - 核心锁 `.unwrap()` 已替换为 `unwrap_or_else(|poisoned| poisoned.into_inner())`（保留中毒后继续工作的能力）。
   - `count_samples` 仍使用精确 `COUNT(*)`（保留启动统计语义；大库可后续改用 reltuples 近似）。
6. **Modbus 窗口容错与重连**：
   - 单个窗口异常不再丢弃其他窗口已读数据；缺失点由 collector 置 Bad。
   - collector 的 `interval` 设置 `MissedTickBehavior::Skip`；重连使用 500ms 起步、上限 30s 的指数退避，成功后清零。
7. **S7/OPC UA 连接策略**：
   - S7 改为常连接复用，按 DB 块合并连续地址读取（跨度 >512 字节时退化为逐点读），支持主机名解析。
   - OPC UA 仍使用匿名 + SecurityPolicy::None；`create_sample_keypair(true)` 保留为 MVP 默认（生产建议配 `pki_dir`）。
8. **JetLinks / Notifier**：
   - JetLinks 发布加 2s 超时；`decimals.min(10)`；处理 `-0.0`。
   - Webhook 增加全局 `Semaphore(16)` 并发上限，超限丢弃并告警。
9. **CLI 与优雅停机**：
   - `--config` / `--port` 缺值或非法、未知参数均报错并退出。
   - axum `with_graceful_shutdown` 监听 Ctrl+C / SIGTERM；采集与报警 task 仍随进程退出（未实现 CancellationToken 全量收尾，属于待增强项）。

## P2（已修复 / 部分）

10. **前端 water 场景**：
    - 泵体颜色改为读取服务端 `snap.alarms` 的 active 状态与级别，不再硬编码 75/18。
    - 关键测点 `quality != GOOD` 时暂停叶轮旋转与管道流动（`.flow-paused`）；water 数值元素补 `data-tag`，质量 Bad 标红。
    - 清水池“示意液位”仍为压力换算示意，未加显式提示（待优化）。
11. **趋势与报警交互**：
    - `renderTabs` 首次渲染改为 `selectTag(state.selected, true)`，打开页面立即拉取历史。
    - `selectTag` 合并请求期间新到的本地实时点，避免切换标签丢点。
    - `drawTrend` 仅在尺寸变化时重设 Canvas；阈值标签纵坐标做边界 clamp。
    - `ackAlarm` 检查 HTTP 状态、禁用按钮、成功后重新拉快照。
12. **API**：
    - 挂载 `TraceLayer`；移除未使用的 `cors` feature。
    - `/api/history` 校验 tag 存在（404）与 `from <= to`（400）。
    - `/api/alarms/{id}/ack` 对未知 alarm 返回 404。
    - 可选 API Token 未实现（README 已注明上公网需反代认证）。
13. **工程规范**：
    - 新增 `Dockerfile`、`.dockerignore`、`deploy/rust-scada.service`、`.github/workflows/ci.yml`（CI 在公开仓库根目录）。
    - `scada 采集平台` 目录名按用户要求保留中文+空格，构建/部署脚本均使用显式路径/引号。

## 验证结果

- `cargo test --workspace`：39 个测试通过（20 core + 19 server）
- PostgreSQL 集成测试（`TEST_DATABASE_URL`）通过
- `cargo clippy --workspace --all-targets -- -D warnings`：见最终交付记录
- `node --check crates/scada-server/web/app.js`：通过