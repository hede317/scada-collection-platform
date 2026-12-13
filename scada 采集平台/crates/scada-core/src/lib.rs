//! scada-core: 工业 SCADA 边缘网关的核心引擎。
//!
//! 模块划分:
//! - `model`: Tag / 报警 / 质量码等共享数据模型
//! - `tag_engine`: 实时点位表（Tag 引擎）
//! - `alarm`: ISA-18.2 简化版报警状态机
//! - `historian`: SQLite 历史数据库（WAL 模式）

pub mod alarm;
pub mod historian;
pub mod model;
pub mod tag_engine;

pub use alarm::AlarmEngine;
pub use historian::{AlarmEventRow, Historian, Sample};
pub use model::*;
pub use tag_engine::{now_ms, TagEngine};
