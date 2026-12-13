use super::ProtocolAdapter;
use crate::config::DeviceConfig;
use anyhow::anyhow;
use async_trait::async_trait;
use scada_core::TagDef;
use std::str::FromStr;
use std::sync::Arc;

use ::opcua::client::prelude::*;
use parking_lot::RwLock;

/// OPC UA 采集适配器（匿名 + SecurityPolicy::None，现场网关最常见配置）。
pub struct OpcUaAdapter {
    url: String,
    session: Option<Arc<RwLock<Session>>>,
}

impl OpcUaAdapter {
    pub fn new(device: &DeviceConfig) -> Self {
        Self {
            url: device.url.clone(),
            session: None,
        }
    }

    async fn connect(&mut self) -> anyhow::Result<()> {
        if self.url.is_empty() {
            anyhow::bail!("OPC UA 设备缺少 url");
        }
        let endpoint = ClientEndpoint::new(self.url.clone());
        let mut client = ClientBuilder::new()
            .application_name("rust-scada-edge")
            .application_uri("urn:rust-scada-edge")
            .product_uri("urn:rust-scada-edge")
            .trust_server_certs(true)
            .create_sample_keypair(true)
            .session_retry_limit(3)
            .default_endpoint("default")
            .endpoint("default", endpoint)
            .client()
            .ok_or_else(|| anyhow!("创建 OPC UA 客户端失败（配置不完整）"))?;

        // 0.12 的 connect_to_endpoint_id 是同步阻塞调用，包进 blocking 线程。
        let url = self.url.clone();
        let session = tokio::task::spawn_blocking(move || {
            client
                .connect_to_endpoint_id(None)
                .map_err(|e| anyhow!("OPC UA 连接 {} 失败: {:?}", url, e))
        })
        .await??;

        tracing::info!(url = %self.url, "OPC UA 已连接");
        self.session = Some(session);
        Ok(())
    }
}

/// 把 OPC UA 原始值按点位定义换算成工程值。
/// OPC UA 与 Modbus/S7 共用同一套 `scale/offset` 语义，避免不同协议下量纲不一致。
fn engineering_value(raw: f64, scale: f64, offset: f64) -> Option<f64> {
    let value = raw * scale + offset;
    value.is_finite().then_some(value)
}

fn variant_to_f64(v: &Variant) -> Option<f64> {
    let val = match v {
        Variant::Boolean(b) => Some(if *b { 1.0 } else { 0.0 }),
        Variant::SByte(x) => Some(*x as f64),
        Variant::Byte(x) => Some(*x as f64),
        Variant::Int16(x) => Some(*x as f64),
        Variant::UInt16(x) => Some(*x as f64),
        Variant::Int32(x) => Some(*x as f64),
        Variant::UInt32(x) => Some(*x as f64),
        Variant::Int64(x) => Some(*x as f64),
        Variant::UInt64(x) => Some(*x as f64),
        Variant::Float(x) => Some(*x as f64),
        Variant::Double(x) => Some(*x),
        Variant::String(s) => s.as_ref().parse::<f64>().ok(),
        _ => None,
    }?;
    val.is_finite().then_some(val)
}

#[async_trait]
impl ProtocolAdapter for OpcUaAdapter {
    fn protocol_name(&self) -> &'static str {
        "opcua"
    }

    async fn read(&mut self, tags: &[TagDef]) -> anyhow::Result<Vec<(String, f64)>> {
        if self.session.is_none() {
            self.connect().await?;
        }
        let session = self.session.clone().unwrap();

        // 保留每个点位的 scale/offset，读取后统一换算工程值。
        let entries: Vec<(String, f64, f64, ReadValueId)> = tags
            .iter()
            .filter(|t| !t.node_id.is_empty())
            .map(|t| {
                let node_id = NodeId::from_str(&t.node_id)
                    .map_err(|e| anyhow!("非法 OPC UA NodeId {}: {:?}", t.node_id, e))?;
                Ok((
                    t.id.clone(),
                    t.scale,
                    t.offset,
                    ReadValueId {
                        node_id,
                        attribute_id: AttributeId::Value as u32,
                        index_range: UAString::null(),
                        data_encoding: QualifiedName::null(),
                    },
                ))
            })
            .collect::<anyhow::Result<_>>()?;
        if entries.is_empty() {
            return Ok(Vec::new());
        }
        let read_ids: Vec<ReadValueId> = entries.iter().map(|(_, _, _, r)| r.clone()).collect();

        let values: Vec<DataValue> =
            match tokio::task::spawn_blocking(move || -> anyhow::Result<Vec<DataValue>> {
                let session = session.read();
                session
                    .read(&read_ids, TimestampsToReturn::Both, 0.0)
                    .map_err(|e| anyhow!("OPC UA 批量读取失败: {:?}", e))
            })
            .await
            {
                Ok(Ok(v)) => v,
                Ok(Err(e)) => {
                    self.session = None;
                    return Err(e);
                }
                Err(e) => {
                    self.session = None;
                    return Err(e.into());
                }
            };

        let mut out = Vec::new();
        for ((tag_id, scale, offset, _), dv) in entries.iter().zip(values.iter()) {
            if let Some(raw) = dv.value.as_ref().and_then(variant_to_f64) {
                if let Some(value) = engineering_value(raw, *scale, *offset) {
                    out.push((tag_id.clone(), value));
                } else {
                    tracing::warn!(tag = %tag_id, raw, scale, offset, "OPC UA 工程值换算后非有限数，跳过");
                }
            } else if let Some(status) = dv.status.as_ref() {
                if status.is_bad() {
                    // 单点权限/断线/节点不存在不应拖垮同设备其他点位；
                    // 未放入 out 的点位由 collector 按设备维度置 Bad。
                    tracing::warn!(tag = %tag_id, status = ?status, "OPC UA 节点质量异常，跳过该点");
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engineering_applies_scale_and_offset() {
        assert_eq!(engineering_value(550.0, 0.1, -5.0), Some(50.0));
        assert_eq!(engineering_value(720.0, 1.0, 0.0), Some(720.0));
    }

    #[test]
    fn engineering_filters_non_finite() {
        assert_eq!(engineering_value(f64::INFINITY, 1.0, 0.0), None);
        assert_eq!(engineering_value(1.0, f64::NAN, 0.0), None);
        assert_eq!(engineering_value(1.0, 1.0, f64::NEG_INFINITY), None);
    }
}
