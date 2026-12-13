use serde::{Deserialize, Serialize};

pub type TimestampMs = i64;

/// 点位质量码。工业现场里"值不可信"比"没有值"更需要被显式表达。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "UPPERCASE")]
pub enum Quality {
    #[default]
    Good,
    Uncertain,
    Bad,
}

impl Quality {
    pub fn as_str(&self) -> &'static str {
        match self {
            Quality::Good => "GOOD",
            Quality::Uncertain => "UNCERTAIN",
            Quality::Bad => "BAD",
        }
    }
}

/// 运行时的点位值（推给前端/API 的快照结构）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TagValue {
    pub id: String,
    pub name: String,
    pub unit: String,
    pub value: f64,
    pub quality: Quality,
    pub ts: TimestampMs,
    pub decimals: u32,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub device_id: String,
}

/// Modbus 寄存器区类型。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RegisterKind {
    Holding,
    Input,
}

/// Modbus 数据类型（大端，寄存器对齐 16 bit）。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DataType {
    U16,
    I16,
    U32,
    F32,
}

impl DataType {
    /// 占用的 16-bit 寄存器数量。
    pub fn width(self) -> u16 {
        match self {
            DataType::U16 | DataType::I16 => 1,
            DataType::U32 | DataType::F32 => 2,
        }
    }

    /// 字节宽度（S7 读取用）。
    pub fn byte_width(self) -> usize {
        match self {
            DataType::U16 | DataType::I16 => 2,
            DataType::U32 | DataType::F32 => 4,
        }
    }
}

fn default_kind() -> RegisterKind {
    RegisterKind::Holding
}

fn default_data_type() -> DataType {
    DataType::U16
}

fn default_scale() -> f64 {
    1.0
}

fn default_decimals() -> u32 {
    1
}

fn default_device_id() -> String {
    "default".into()
}

/// 西门子 S7 数据块地址。
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct S7Address {
    pub db: i32,
    #[serde(default)]
    pub offset: i32,
}

/// 内置模拟器的数据生成参数。只有 `--demo` 模式使用。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SimSpec {
    #[serde(default)]
    pub base: f64,
    #[serde(default)]
    pub amplitude: f64,
    #[serde(default = "default_period_s")]
    pub period_s: f64,
    #[serde(default)]
    pub phase: f64,
    #[serde(default)]
    pub noise: f64,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
}

fn default_period_s() -> f64 {
    60.0
}

/// 点位定义（来自配置文件）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TagDef {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub unit: String,
    /// 0 基址寄存器地址（不是 40001 这种 1 基址写法）。
    #[serde(default)]
    pub register: u16,
    #[serde(default = "default_kind")]
    pub kind: RegisterKind,
    #[serde(default = "default_data_type")]
    pub data_type: DataType,
    /// 工程值 = 原始值 * scale + offset
    #[serde(default = "default_scale")]
    pub scale: f64,
    #[serde(default)]
    pub offset: f64,
    #[serde(default = "default_decimals")]
    pub decimals: u32,
    /// UI 分组，例如 "进水" / "泵组" / "出水"。
    #[serde(default)]
    pub group: String,
    /// 所属设备 id；旧配置不填时全部归到 "default" 设备。
    #[serde(default = "default_device_id")]
    pub device_id: String,
    /// OPC UA NodeId，例如 "ns=2;s=Channel1.Device1.PV"。
    #[serde(default)]
    pub node_id: String,
    /// 西门子 S7 地址（仅 protocol = "s7" 时使用）。
    #[serde(default)]
    pub s7: Option<S7Address>,
    /// 内置模拟器参数（仅 --demo 时使用）。
    #[serde(default)]
    pub sim: Option<SimSpec>,
}

impl Default for TagDef {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            unit: String::new(),
            register: 0,
            kind: RegisterKind::Holding,
            data_type: DataType::U16,
            scale: 1.0,
            offset: 0.0,
            decimals: 1,
            group: String::new(),
            device_id: default_device_id(),
            node_id: String::new(),
            s7: None,
            sim: None,
        }
    }
}

impl TagDef {
    pub fn width(&self) -> u16 {
        self.data_type.width()
    }

    /// 把 Modbus 原始寄存器解析成工程值。
    pub fn decode(&self, regs: &[u16], base: u16) -> Option<f64> {
        let idx = self.register.checked_sub(base)? as usize;
        let raw = match self.data_type {
            DataType::U16 => *regs.get(idx)? as f64,
            DataType::I16 => *regs.get(idx)? as i16 as f64,
            DataType::U32 => {
                let hi = *regs.get(idx)? as u32;
                let lo = *regs.get(idx + 1)? as u32;
                ((hi << 16) | lo) as f64
            }
            DataType::F32 => {
                let hi = *regs.get(idx)? as u32;
                let lo = *regs.get(idx + 1)? as u32;
                f32::from_bits((hi << 16) | lo) as f64
            }
        };
        if raw.is_finite() {
            let v = raw * self.scale + self.offset;
            v.is_finite().then_some(v)
        } else {
            None
        }
    }

    /// 把 S7 原始字节（大端）解析成工程值。
    pub fn decode_s7_bytes(&self, bytes: &[u8]) -> Option<f64> {
        let raw = match self.data_type {
            DataType::U16 => u16::from_be_bytes(bytes.get(0..2)?.try_into().ok()?) as f64,
            DataType::I16 => i16::from_be_bytes(bytes.get(0..2)?.try_into().ok()?) as f64,
            DataType::U32 => u32::from_be_bytes(bytes.get(0..4)?.try_into().ok()?) as f64,
            DataType::F32 => f32::from_be_bytes(bytes.get(0..4)?.try_into().ok()?) as f64,
        };
        if raw.is_finite() {
            let v = raw * self.scale + self.offset;
            v.is_finite().then_some(v)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum AlarmLevel {
    Info,
    Warning,
    Critical,
}

impl AlarmLevel {
    pub fn as_str(&self) -> &'static str {
        match self {
            AlarmLevel::Info => "info",
            AlarmLevel::Warning => "warning",
            AlarmLevel::Critical => "critical",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AlarmCondition {
    High,
    HighHigh,
    Low,
    LowLow,
}

impl AlarmCondition {
    pub fn is_high(self) -> bool {
        matches!(self, AlarmCondition::High | AlarmCondition::HighHigh)
    }
}

/// 报警规则（来自配置文件）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlarmRule {
    pub id: String,
    pub tag_id: String,
    pub name: String,
    pub level: AlarmLevel,
    pub condition: AlarmCondition,
    pub threshold: f64,
    /// 条件持续多久后才真正激活（毫秒），用于过滤毛刺。
    #[serde(default)]
    pub delay_ms: u64,
    /// 回差（死区），恢复需要越过 threshold ± deadband。
    #[serde(default)]
    pub deadband: f64,
}

/// ISA-18.2 简化报警状态。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AlarmState {
    Normal,
    ActiveUnacked,
    ActiveAcked,
    ClearedUnacked,
}

impl AlarmState {
    pub fn as_str(&self) -> &'static str {
        match self {
            AlarmState::Normal => "normal",
            AlarmState::ActiveUnacked => "active_unacked",
            AlarmState::ActiveAcked => "active_acked",
            AlarmState::ClearedUnacked => "cleared_unacked",
        }
    }
}

/// 报警快照（推给前端）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlarmSnapshot {
    pub id: String,
    pub tag_id: String,
    pub name: String,
    pub level: AlarmLevel,
    pub condition: AlarmCondition,
    pub threshold: f64,
    /// 未收到有效值时为 None，避免 NaN 被序列化成 null 后与数字类型混淆。
    pub value: Option<f64>,
    pub state: AlarmState,
    pub active: bool,
    pub acked: bool,
    pub active_since: Option<TimestampMs>,
    pub last_change: TimestampMs,
    pub message: String,
}

/// 报警事件（落历史库 / 推 Webhook）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlarmEvent {
    pub alarm_id: String,
    pub tag_id: String,
    pub level: AlarmLevel,
    pub message: String,
    pub value: f64,
    /// "ACTIVATED" / "CLEARED" / "ACKED"
    pub state: String,
    pub ts: TimestampMs,
}
