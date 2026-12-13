use super::ProtocolAdapter;
use crate::config::DeviceConfig;
use anyhow::{anyhow, Context};
use async_trait::async_trait;
use scada_core::TagDef;
use std::net::IpAddr;
use std::time::Duration;

/// 西门子 S7 采集适配器（S7comm，PG 连接，端口 102）。
///
/// `s7` crate 是同步 API，这里用 spawn_blocking 包进异步运行时。
/// MVP 每次轮询重新建连接，现场稳定后可改成常连接。
pub struct S7Adapter {
    host: String,
    rack: u16,
    slot: u16,
}

impl S7Adapter {
    pub fn new(device: &DeviceConfig) -> Self {
        Self {
            host: device.host.clone(),
            rack: device.rack,
            slot: device.slot,
        }
    }
}

#[async_trait]
impl ProtocolAdapter for S7Adapter {
    fn protocol_name(&self) -> &'static str {
        "s7"
    }

    async fn read(&mut self, tags: &[TagDef]) -> anyhow::Result<Vec<(String, f64)>> {
        let host: IpAddr = self
            .host
            .parse()
            .with_context(|| format!("S7 host {} 不是合法 IP", self.host))?;
        let rack = self.rack;
        let slot = self.slot;
        let tags = tags.to_vec();

        let values = tokio::task::spawn_blocking(move || -> anyhow::Result<Vec<(String, f64)>> {
            let mut opts = s7::tcp::Options::new(host, rack, slot, s7::transport::Connection::PG);
            opts.read_timeout = Duration::from_secs(2);
            opts.write_timeout = Duration::from_secs(2);
            let transport = s7::tcp::Transport::connect(opts)?;
            let mut client = s7::client::Client::new(transport)?;

            let mut out = Vec::new();
            for tag in tags {
                let addr = tag
                    .s7
                    .ok_or_else(|| anyhow!("点位 {} 缺少 [tags.s7] 地址配置", tag.id))?;
                let size = tag.data_type.byte_width() as i32;
                let mut buf = vec![0u8; size as usize];
                client.ag_read(addr.db, addr.offset, size, &mut buf)?;
                let value = tag
                    .decode_s7_bytes(&buf)
                    .ok_or_else(|| anyhow!("点位 {} S7 原始数据解码失败", tag.id))?;
                out.push((tag.id.clone(), value));
            }
            Ok(out)
        })
        .await??;

        Ok(values)
    }
}