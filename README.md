# scada 采集平台（公开审计镜像）

本仓库是 rust-scada 的公开审计镜像，代码与文档位于 [`scada 采集平台/`](./scada%20%E9%87%87%E9%9B%86%E5%B9%B3%E5%8F%B0)。

- 定位：Rust 轻量 SCADA 边缘网关 + Web 监控
- 采集：Modbus TCP / OPC UA / Siemens S7（只读）
- 存储：SQLite（边缘）/ PostgreSQL + TimescaleDB（中心）
- 集成：JetLinks MQTT 上报、Windmill/飞书 Webhook
- 场景：水处理、光伏储能+柴发微电网、智慧大棚、制造产线

审计入口：

1. [`scada 采集平台/docs/AUDIT-CHECKLIST.md`](./scada%20%E9%87%87%E9%9B%86%E5%B9%B3%E5%8F%B0/docs/AUDIT-CHECKLIST.md)
2. [`scada 采集平台/docs/ARCHITECTURE.md`](./scada%20%E9%87%87%E9%9B%86%E5%B9%B3%E5%8F%B0/docs/ARCHITECTURE.md)
3. [`scada 采集平台/README.md`](./scada%20%E9%87%87%E9%9B%86%E5%B9%B3%E5%8F%B0/README.md)

审计修复记录：

- [`scada 采集平台/issues/2026-12-13-rust-scada-audit-fixes.md`](./scada%20%E9%87%87%E9%9B%86%E5%B9%B3%E5%8F%B0/issues/2026-12-13-rust-scada-audit-fixes.md)

当前验证：`cargo test --workspace` 39 项通过；`cargo clippy --workspace --all-targets -- -D warnings` 通过；`cargo fmt --check` 通过。

License: MIT