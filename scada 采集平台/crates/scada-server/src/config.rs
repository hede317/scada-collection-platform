use scada_core::{AlarmCondition, AlarmLevel, AlarmRule, DataType, RegisterKind, SimSpec, TagDef};
use serde::Deserialize;

/// (device_id, register_kind) -> 已占用寄存器区间列表。
type ModbusRangeMap = std::collections::HashMap<(String, String), Vec<(u32, u32, String)>>;

#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub site: SiteConfig,
    #[serde(default)]
    pub server: ServerConfig,
    #[serde(default)]
    pub collector: CollectorConfig,
    #[serde(default)]
    pub historian: HistorianConfig,
    #[serde(default)]
    pub jetlinks: JetLinksConfig,
    #[serde(default)]
    pub webhooks: Vec<WebhookConfig>,
    /// 设备列表；不填时回退到 [collector] 里的单个 Modbus 设备。
    #[serde(default)]
    pub devices: Vec<DeviceConfig>,
    #[serde(default)]
    pub tags: Vec<TagDef>,
    #[serde(default)]
    pub alarms: Vec<AlarmRule>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SiteConfig {
    pub name: String,
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub location: String,
    /// 场景类型：water / pv_microgrid / greenhouse / factory。
    #[serde(default)]
    pub scenario: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ServerConfig {
    pub bind: String,
    pub port: u16,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CollectorConfig {
    pub modbus_host: String,
    pub modbus_port: u16,
    pub poll_interval_ms: u64,
    pub reconnect_delay_ms: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HistorianConfig {
    #[serde(default)]
    pub backend: HistorianBackend,
    #[serde(default = "default_sqlite_path")]
    pub path: String,
    #[serde(default)]
    pub url: String,
    #[serde(default = "default_sample_interval")]
    pub sample_interval_ms: u64,
    #[serde(default = "default_retention_days")]
    pub retention_days: i64,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum HistorianBackend {
    #[default]
    Sqlite,
    Postgres,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ProtocolType {
    #[default]
    ModbusTcp,
    OpcUa,
    S7,
}

impl ProtocolType {
    pub fn as_str(self) -> &'static str {
        match self {
            ProtocolType::ModbusTcp => "modbus_tcp",
            ProtocolType::OpcUa => "opcua",
            ProtocolType::S7 => "s7",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct DeviceConfig {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub protocol: ProtocolType,
    #[serde(default = "default_host")]
    pub host: String,
    #[serde(default = "default_modbus_port")]
    pub port: u16,
    #[serde(default = "default_unit_id")]
    pub unit_id: u8,
    /// S7 rack / slot
    #[serde(default)]
    pub rack: u16,
    #[serde(default = "default_s7_slot")]
    pub slot: u16,
    /// OPC UA endpoint，例如 opc.tcp://192.168.1.10:4840
    #[serde(default)]
    pub url: String,
    /// 单设备轮询周期；不填使用 [collector].poll_interval_ms
    #[serde(default)]
    pub poll_interval_ms: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct JetLinksConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_host")]
    pub host: String,
    #[serde(default = "default_mqtt_port")]
    pub port: u16,
    #[serde(default = "default_mqtt_client_id")]
    pub client_id: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub product_id: String,
    #[serde(default = "default_device_id_value")]
    pub device_id: String,
    #[serde(default = "default_publish_interval")]
    pub publish_interval_ms: u64,
    /// 支持 {product_id} / {device_id} 占位符。
    #[serde(default = "default_jetlinks_topic")]
    pub topic: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct WebhookConfig {
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub kind: WebhookKind,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// 只推送指定级别及以上：info / warning / critical
    #[serde(default = "default_webhook_level")]
    pub min_level: AlarmLevel,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum WebhookKind {
    #[default]
    Generic,
    Feishu,
}

impl Default for SiteConfig {
    fn default() -> Self {
        Self {
            name: "水处理站演示".into(),
            code: "DEMO-01".into(),
            location: "本地模拟".into(),
            scenario: "water".into(),
        }
    }
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            bind: "0.0.0.0".into(),
            port: 8080,
        }
    }
}

impl Default for CollectorConfig {
    fn default() -> Self {
        Self {
            modbus_host: "127.0.0.1".into(),
            modbus_port: 5020,
            poll_interval_ms: 1000,
            reconnect_delay_ms: 2000,
        }
    }
}

impl Default for HistorianConfig {
    fn default() -> Self {
        Self {
            backend: HistorianBackend::Sqlite,
            path: default_sqlite_path(),
            url: String::new(),
            sample_interval_ms: default_sample_interval(),
            retention_days: default_retention_days(),
        }
    }
}

impl Default for JetLinksConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            host: default_host(),
            port: default_mqtt_port(),
            client_id: default_mqtt_client_id(),
            username: String::new(),
            password: String::new(),
            product_id: String::new(),
            device_id: default_device_id_value(),
            publish_interval_ms: default_publish_interval(),
            topic: default_jetlinks_topic(),
        }
    }
}

impl Default for DeviceConfig {
    fn default() -> Self {
        Self {
            id: "default".into(),
            name: "默认 Modbus 设备".into(),
            protocol: ProtocolType::ModbusTcp,
            host: default_host(),
            port: default_modbus_port(),
            unit_id: default_unit_id(),
            rack: 0,
            slot: default_s7_slot(),
            url: String::new(),
            poll_interval_ms: None,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self::demo()
    }
}

impl Config {
    /// 优先级：显式 --config 路径 > 当前目录 config.toml > 内置演示配置。
    pub fn load(path: Option<&str>) -> anyhow::Result<Self> {
        let mut cfg = if let Some(p) = path {
            let text = std::fs::read_to_string(p)
                .map_err(|e| anyhow::anyhow!("读取配置文件 {} 失败: {}", p, e))?;
            let cfg: Config = toml::from_str(&text)
                .map_err(|e| anyhow::anyhow!("解析配置文件 {} 失败: {}", p, e))?;
            tracing::info!(path = p, "已加载配置文件");
            cfg
        } else if std::path::Path::new("config.toml").exists() {
            let text = std::fs::read_to_string("config.toml")?;
            let cfg: Config = toml::from_str(&text)?;
            tracing::info!("已加载 ./config.toml");
            cfg
        } else {
            tracing::info!("未找到配置文件，使用内置演示配置（水处理站）");
            Self::demo()
        };
        cfg.apply_env_with(|k| std::env::var(k).ok());
        Ok(cfg)
    }

    /// 用环境变量覆盖敏感连接串/凭证，避免把明文密码写进配置文件。
    pub fn apply_env_with<F>(&mut self, get_env: F)
    where
        F: Fn(&str) -> Option<String>,
    {
        if let Some(url) = get_env("SCADA_HISTORIAN_URL").filter(|s| !s.is_empty()) {
            self.historian.url = url;
        }
        if let Some(u) = get_env("SCADA_JETLINKS_USERNAME").filter(|s| !s.is_empty()) {
            self.jetlinks.username = u;
        }
        if let Some(p) = get_env("SCADA_JETLINKS_PASSWORD").filter(|s| !s.is_empty()) {
            self.jetlinks.password = p;
        }
    }

    /// 实际生效的设备列表：显式 devices 优先，否则回退到 [collector] 的单个 Modbus 设备。
    pub fn effective_devices(&self) -> Vec<DeviceConfig> {
        if !self.devices.is_empty() {
            return self.devices.clone();
        }
        vec![DeviceConfig {
            id: "default".into(),
            name: "默认 Modbus 设备".into(),
            protocol: ProtocolType::ModbusTcp,
            host: self.collector.modbus_host.clone(),
            port: self.collector.modbus_port,
            unit_id: 1,
            rack: 0,
            slot: 1,
            url: String::new(),
            poll_interval_ms: Some(self.collector.poll_interval_ms),
        }]
    }

    /// 单设备配置时，把未显式声明 device_id 的点位自动归属到该设备。
    /// 多设备配置必须显式写 device_id，避免把点位误采到错误设备。
    pub fn normalize(&mut self) {
        let devices = self.effective_devices();
        if devices.len() == 1 {
            let id = devices[0].id.clone();
            for tag in &mut self.tags {
                if tag.device_id == "default" {
                    tag.device_id = id.clone();
                }
            }
        }
    }

    /// 校验配置一致性（应在 normalize() 之后调用）。
    pub fn validate(&self) -> anyhow::Result<()> {
        use std::collections::{HashMap, HashSet};
        use std::str::FromStr;

        let devices = self.effective_devices();
        let mut dev_ids = HashSet::new();
        let mut device_map: HashMap<&str, &DeviceConfig> = HashMap::new();
        for d in &devices {
            if d.id.trim().is_empty() {
                anyhow::bail!("设备 id 不能为空");
            }
            if !dev_ids.insert(d.id.as_str()) {
                anyhow::bail!("存在重复的设备 id: {}", d.id);
            }
            device_map.insert(d.id.as_str(), d);
        }

        let mut tag_ids = HashSet::new();
        let mut modbus_ranges: ModbusRangeMap = HashMap::new();
        for t in &self.tags {
            if !tag_ids.insert(t.id.as_str()) {
                anyhow::bail!("存在重复的点位 id: {}", t.id);
            }
            let device = device_map.get(t.device_id.as_str()).ok_or_else(|| {
                anyhow::anyhow!(
                    "点位 {} 的 device_id={} 未在 [[devices]] 中定义",
                    t.id,
                    t.device_id
                )
            })?;

            if !t.scale.is_finite() || t.scale == 0.0 {
                anyhow::bail!("点位 {} 的 scale 必须是非零有限数", t.id);
            }
            if !t.offset.is_finite() {
                anyhow::bail!("点位 {} 的 offset 必须是有限数", t.id);
            }

            match device.protocol {
                ProtocolType::OpcUa => {
                    if !device.url.starts_with("opc.tcp://") {
                        anyhow::bail!("OPC UA 设备 {} 的 url 必须以 opc.tcp:// 开头", device.id);
                    }
                    if t.node_id.trim().is_empty() {
                        anyhow::bail!("OPC UA 点位 {} 缺少 node_id", t.id);
                    }
                    if ::opcua::types::NodeId::from_str(&t.node_id).is_err() {
                        anyhow::bail!("OPC UA 点位 {} 的 node_id 非法: {}", t.id, t.node_id);
                    }
                }
                ProtocolType::S7 => {
                    if device.host.trim().is_empty() {
                        anyhow::bail!("S7 设备 {} 的 host 不能为空", device.id);
                    }
                    let addr = t.s7.ok_or_else(|| {
                        anyhow::anyhow!("S7 点位 {} 缺少 [tags.s7] 地址配置", t.id)
                    })?;
                    if addr.db < 1 {
                        anyhow::bail!("S7 点位 {} 的 db 必须 >= 1", t.id);
                    }
                    if addr.offset < 0 {
                        anyhow::bail!("S7 点位 {} 的 offset 不能为负数", t.id);
                    }
                }
                ProtocolType::ModbusTcp => {
                    if device.host.trim().is_empty() {
                        anyhow::bail!("Modbus 设备 {} 的 host 不能为空", device.id);
                    }
                    let end = t.register as u32 + t.width() as u32;
                    if end > 65_536 {
                        anyhow::bail!("Modbus 点位 {} 寄存器越界: {}..{}", t.id, t.register, end);
                    }
                    modbus_ranges
                        .entry((t.device_id.clone(), format!("{:?}", t.kind)))
                        .or_default()
                        .push((t.register as u32, end, t.id.clone()));
                }
            }
        }

        // 同设备、同寄存器区内的区间不能重叠，否则同一轮询会读到错位数据。
        for ((device_id, kind), mut ranges) in modbus_ranges {
            ranges.sort_by_key(|r| r.0);
            for pair in ranges.windows(2) {
                if pair[1].0 < pair[0].1 {
                    anyhow::bail!(
                        "Modbus 点位寄存器重叠: {} 与 {}（设备 {} / {}）",
                        pair[0].2,
                        pair[1].2,
                        device_id,
                        kind
                    );
                }
            }
        }

        let mut alarm_ids = HashSet::new();
        for a in &self.alarms {
            if !alarm_ids.insert(a.id.as_str()) {
                anyhow::bail!("存在重复的报警 id: {}", a.id);
            }
            if !tag_ids.contains(a.tag_id.as_str()) {
                anyhow::bail!("报警 {} 引用了不存在的点位 {}", a.id, a.tag_id);
            }
            if !a.threshold.is_finite() {
                anyhow::bail!("报警 {} 的 threshold 必须是有限数", a.id);
            }
            if !a.deadband.is_finite() || a.deadband < 0.0 {
                anyhow::bail!("报警 {} 的 deadband 必须是非负有限数", a.id);
            }
        }
        Ok(())
    }

    /// 内置演示配置：12 个点位 + 6 条报警（水处理站）。
    pub fn demo() -> Self {
        let tag = |id: &str,
                   name: &str,
                   unit: &str,
                   register: u16,
                   data_type: DataType,
                   scale: f64,
                   decimals: u32,
                   group: &str,
                   sim: SimSpec| TagDef {
            id: id.into(),
            name: name.into(),
            unit: unit.into(),
            register,
            kind: RegisterKind::Holding,
            data_type,
            scale,
            offset: 0.0,
            decimals,
            group: group.into(),
            device_id: "default".into(),
            node_id: String::new(),
            s7: None,
            sim: Some(sim),
        };

        let alarm = |id: &str,
                     tag_id: &str,
                     name: &str,
                     level: AlarmLevel,
                     condition: AlarmCondition,
                     threshold: f64,
                     delay_ms: u64,
                     deadband: f64| AlarmRule {
            id: id.into(),
            tag_id: tag_id.into(),
            name: name.into(),
            level,
            condition,
            threshold,
            delay_ms,
            deadband,
        };

        let sim = |base: f64, amplitude: f64, period_s: f64| SimSpec {
            base,
            amplitude,
            period_s,
            ..Default::default()
        };

        Self {
            site: SiteConfig::default(),
            server: ServerConfig::default(),
            collector: CollectorConfig::default(),
            historian: HistorianConfig::default(),
            jetlinks: JetLinksConfig::default(),
            webhooks: Vec::new(),
            devices: vec![DeviceConfig {
                port: 5020,
                ..DeviceConfig::default()
            }],
            tags: vec![
                tag(
                    "tank_level",
                    "原水池液位",
                    "%",
                    0,
                    DataType::U16,
                    0.1,
                    1,
                    "原水池",
                    sim(65.0, 14.0, 60.0),
                ),
                tag(
                    "inflow",
                    "进水流量",
                    "m³/h",
                    1,
                    DataType::U32,
                    0.1,
                    1,
                    "进水",
                    sim(120.0, 18.0, 90.0),
                ),
                tag(
                    "outflow",
                    "出水流量",
                    "m³/h",
                    3,
                    DataType::U16,
                    0.1,
                    1,
                    "出水",
                    sim(112.0, 14.0, 120.0),
                ),
                tag(
                    "pressure",
                    "出水压力",
                    "MPa",
                    4,
                    DataType::U16,
                    0.01,
                    2,
                    "出水",
                    sim(0.46, 0.04, 60.0),
                ),
                tag(
                    "pump1_current",
                    "1#泵电流",
                    "A",
                    5,
                    DataType::U16,
                    0.1,
                    1,
                    "泵组",
                    sim(14.5, 1.8, 48.0),
                ),
                tag(
                    "pump1_speed",
                    "1#泵转速",
                    "rpm",
                    6,
                    DataType::U16,
                    1.0,
                    0,
                    "泵组",
                    sim(1470.0, 12.0, 30.0),
                ),
                tag(
                    "motor_temp",
                    "1#泵电机温度",
                    "°C",
                    7,
                    DataType::U16,
                    0.1,
                    1,
                    "泵组",
                    SimSpec {
                        base: 71.0,
                        amplitude: 6.0,
                        period_s: 240.0,
                        phase: 1.2,
                        noise: 1.5,
                        ..Default::default()
                    },
                ),
                tag(
                    "ph",
                    "出水 pH",
                    "pH",
                    8,
                    DataType::U16,
                    0.01,
                    2,
                    "水质",
                    sim(7.25, 0.25, 150.0),
                ),
                tag(
                    "conductivity",
                    "电导率",
                    "µS/cm",
                    9,
                    DataType::U16,
                    1.0,
                    0,
                    "水质",
                    sim(420.0, 40.0, 210.0),
                ),
                tag(
                    "pump2_current",
                    "2#泵电流",
                    "A",
                    10,
                    DataType::U16,
                    0.1,
                    1,
                    "泵组",
                    SimSpec {
                        base: 13.8,
                        amplitude: 1.5,
                        period_s: 66.0,
                        phase: 2.0,
                        ..Default::default()
                    },
                ),
                tag(
                    "pump2_speed",
                    "2#泵转速",
                    "rpm",
                    11,
                    DataType::U16,
                    1.0,
                    0,
                    "泵组",
                    SimSpec {
                        base: 1465.0,
                        amplitude: 10.0,
                        period_s: 36.0,
                        phase: 1.0,
                        ..Default::default()
                    },
                ),
                tag(
                    "discharge_pressure",
                    "管网压力",
                    "MPa",
                    12,
                    DataType::U16,
                    0.01,
                    2,
                    "出水",
                    sim(0.42, 0.03, 72.0),
                ),
            ],
            alarms: vec![
                alarm(
                    "tank_level_high",
                    "tank_level",
                    "原水池液位高",
                    AlarmLevel::Warning,
                    AlarmCondition::High,
                    80.0,
                    3000,
                    2.0,
                ),
                alarm(
                    "tank_level_low",
                    "tank_level",
                    "原水池液位低",
                    AlarmLevel::Warning,
                    AlarmCondition::Low,
                    30.0,
                    5000,
                    2.0,
                ),
                alarm(
                    "motor_temp_high",
                    "motor_temp",
                    "1#泵电机温度高",
                    AlarmLevel::Critical,
                    AlarmCondition::High,
                    75.0,
                    5000,
                    2.0,
                ),
                alarm(
                    "pressure_low",
                    "pressure",
                    "出水压力低",
                    AlarmLevel::Warning,
                    AlarmCondition::Low,
                    0.35,
                    3000,
                    0.02,
                ),
                alarm(
                    "ph_high",
                    "ph",
                    "出水 pH 偏高",
                    AlarmLevel::Info,
                    AlarmCondition::High,
                    7.8,
                    5000,
                    0.1,
                ),
                alarm(
                    "pump1_current_high",
                    "pump1_current",
                    "1#泵电流高",
                    AlarmLevel::Warning,
                    AlarmCondition::High,
                    18.0,
                    2000,
                    0.5,
                ),
            ],
        }
    }
}

fn default_sqlite_path() -> String {
    "data/scada.db".into()
}

fn default_sample_interval() -> u64 {
    1000
}

fn default_retention_days() -> i64 {
    7
}

fn default_host() -> String {
    "127.0.0.1".into()
}

fn default_modbus_port() -> u16 {
    502
}

fn default_unit_id() -> u8 {
    1
}

fn default_s7_slot() -> u16 {
    1
}

fn default_mqtt_port() -> u16 {
    1883
}

fn default_mqtt_client_id() -> String {
    "rust-scada-edge".into()
}

fn default_device_id_value() -> String {
    "scada-edge-01".into()
}

fn default_publish_interval() -> u64 {
    5000
}

fn default_jetlinks_topic() -> String {
    "/{product_id}/{device_id}/properties/report".into()
}

fn default_true() -> bool {
    true
}

fn default_webhook_level() -> AlarmLevel {
    AlarmLevel::Warning
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_config_is_consistent() {
        let cfg = Config::demo();
        assert_eq!(cfg.tags.len(), 12);
        assert_eq!(cfg.alarms.len(), 6);
        assert_eq!(cfg.effective_devices().len(), 1);
        for alarm in &cfg.alarms {
            assert!(
                cfg.tags.iter().any(|t| t.id == alarm.tag_id),
                "报警 {} 引用了不存在的点位",
                alarm.id
            );
        }
    }

    #[test]
    fn effective_devices_falls_back_to_collector() {
        let mut cfg = Config::demo();
        cfg.devices.clear();
        cfg.collector.modbus_host = "192.168.1.50".into();
        let devices = cfg.effective_devices();
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].host, "192.168.1.50");
        assert_eq!(devices[0].protocol, ProtocolType::ModbusTcp);
    }

    #[test]
    fn normalize_assigns_single_device() {
        let text = include_str!("../../../configs/pv-microgrid.toml");
        let mut cfg: Config = toml::from_str(text).unwrap();
        cfg.normalize();
        assert!(cfg.tags.iter().all(|t| t.device_id == "pv_site"));
    }

    #[test]
    fn parse_pv_scenario_file() {
        let text = include_str!("../../../configs/pv-microgrid.toml");
        let cfg: Config = toml::from_str(text).unwrap();
        assert!(!cfg.tags.is_empty());
        assert!(cfg.tags.iter().all(|t| t.sim.is_some()));
        assert!(cfg
            .alarms
            .iter()
            .all(|a| cfg.tags.iter().any(|t| t.id == a.tag_id)));
    }

    #[test]
    fn parse_greenhouse_scenario_file() {
        let text = include_str!("../../../configs/greenhouse.toml");
        let cfg: Config = toml::from_str(text).unwrap();
        assert!(!cfg.tags.is_empty());
        assert!(cfg.tags.iter().all(|t| t.sim.is_some()));
    }

    #[test]
    fn parse_all_builtin_scenarios() {
        for (name, text) in [
            ("water", include_str!("../../../configs/water.toml")),
            ("pv", include_str!("../../../configs/pv-microgrid.toml")),
            (
                "greenhouse",
                include_str!("../../../configs/greenhouse.toml"),
            ),
            ("factory", include_str!("../../../configs/factory.toml")),
        ] {
            let mut cfg: Config = toml::from_str(text).unwrap();
            cfg.normalize();
            cfg.validate()
                .unwrap_or_else(|e| panic!("{name} 配置校验失败: {e}"));
            assert!(!cfg.tags.is_empty(), "{name} tags 不应为空");
            assert!(
                cfg.tags.iter().all(|t| t.sim.is_some()),
                "{name} 应全部有 sim"
            );
        }
    }

    #[test]
    fn env_overrides_sensitive_fields() {
        let mut cfg = Config::demo();
        cfg.apply_env_with(|k| match k {
            "SCADA_HISTORIAN_URL" => Some("postgres://u:p@db/scada".into()),
            "SCADA_JETLINKS_USERNAME" => Some("jl_user".into()),
            "SCADA_JETLINKS_PASSWORD" => Some("jl_pass".into()),
            _ => None,
        });
        assert_eq!(cfg.historian.url, "postgres://u:p@db/scada");
        assert_eq!(cfg.jetlinks.username, "jl_user");
        assert_eq!(cfg.jetlinks.password, "jl_pass");
    }

    #[test]
    fn validate_rejects_unknown_device_or_tag() {
        let mut cfg = Config::demo();
        cfg.normalize();
        assert!(cfg.validate().is_ok());
        cfg.tags[0].device_id = "missing_dev".into();
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn validate_rejects_invalid_numeric_and_overlap() {
        let mut cfg = Config::demo();
        cfg.normalize();
        cfg.tags[0].scale = 0.0;
        assert!(cfg.validate().is_err());

        let mut cfg = Config::demo();
        cfg.normalize();
        cfg.alarms[0].deadband = -1.0;
        assert!(cfg.validate().is_err());

        let mut cfg = Config::demo();
        cfg.normalize();
        cfg.tags[1].register = cfg.tags[0].register; // u32 与 u16 起始重叠
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn validate_checks_protocol_required_fields() {
        let mut cfg = Config::demo();
        cfg.normalize();
        cfg.devices[0].protocol = ProtocolType::OpcUa;
        cfg.devices[0].url = "http://not-opcua".into();
        assert!(cfg.validate().is_err());

        let mut cfg = Config::demo();
        cfg.normalize();
        cfg.devices[0].protocol = ProtocolType::S7;
        // demo 点位没有 s7 地址
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn parse_postgres_historian_config() {
        let text = r#"
[historian]
backend = "postgres"
url = "postgres://scada:scada@127.0.0.1:5432/scada"
"#;
        let cfg: Config = toml::from_str(text).unwrap();
        assert_eq!(cfg.historian.backend, HistorianBackend::Postgres);
    }
}
