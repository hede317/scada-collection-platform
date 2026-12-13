pub mod modbus;
pub mod opcua;
pub mod s7;

use crate::config::{DeviceConfig, ProtocolType};
use async_trait::async_trait;
use scada_core::TagDef;

/// 统一协议适配器接口。采集器只依赖这个 trait，新增协议不影响采集调度。
#[async_trait]
pub trait ProtocolAdapter: Send {
    async fn read(&mut self, tags: &[TagDef]) -> anyhow::Result<Vec<(String, f64)>>;
    fn protocol_name(&self) -> &'static str;
}

pub fn build_adapter(device: &DeviceConfig) -> anyhow::Result<Box<dyn ProtocolAdapter>> {
    match device.protocol {
        ProtocolType::ModbusTcp => Ok(Box::new(modbus::ModbusAdapter::new(device))),
        ProtocolType::OpcUa => Ok(Box::new(opcua::OpcUaAdapter::new(device))),
        ProtocolType::S7 => Ok(Box::new(s7::S7Adapter::new(device))),
    }
}
