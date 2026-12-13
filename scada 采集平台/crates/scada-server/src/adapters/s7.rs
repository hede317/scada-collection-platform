use super::ProtocolAdapter;
use crate::config::DeviceConfig;
use anyhow::{anyhow, Context};
use async_trait::async_trait;
use scada_core::TagDef;
use std::collections::BTreeMap;
use std::net::{IpAddr, ToSocketAddrs};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// 西门子 S7 采集适配器（S7comm，PG 连接，端口 102）。
///
/// 使用常连接复用，并按 DB 块合并连续地址读取，降低 PLC 连接数和 PDU 往返。
pub struct S7Adapter {
    host: String,
    rack: u16,
    slot: u16,
    client: Arc<Mutex<Option<s7::client::Client<s7::tcp::Transport>>>>,
}

impl S7Adapter {
    pub fn new(device: &DeviceConfig) -> Self {
        Self {
            host: device.host.clone(),
            rack: device.rack,
            slot: device.slot,
            client: Arc::new(Mutex::new(None)),
        }
    }
}

fn resolve_host(host: &str) -> anyhow::Result<IpAddr> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(ip);
    }
    (host, 102)
        .to_socket_addrs()
        .with_context(|| format!("S7 host 解析失败: {}", host))?
        .next()
        .map(|addr| addr.ip())
        .ok_or_else(|| anyhow!("S7 host 无法解析: {}", host))
}

fn read_group(
    client: &mut s7::client::Client<s7::tcp::Transport>,
    db: i32,
    group: &[TagDef],
) -> anyhow::Result<Vec<(String, f64)>> {
    let mut out = Vec::new();
    let min_offset = group
        .iter()
        .filter_map(|t| t.s7.map(|a| a.offset))
        .min()
        .ok_or_else(|| anyhow!("S7 点位组缺少 offset"))?;
    let max_end = group
        .iter()
        .filter_map(|t| t.s7.map(|a| a.offset + t.data_type.byte_width() as i32))
        .max()
        .ok_or_else(|| anyhow!("S7 点位组缺少 offset"))?;
    let span = max_end - min_offset;

    if span <= 512 {
        let mut buffer = vec![0u8; span as usize];
        client.ag_read(db, min_offset, span, &mut buffer)?;
        for tag in group {
            let addr = tag
                .s7
                .ok_or_else(|| anyhow!("点位 {} 缺少 s7 地址", tag.id))?;
            let relative = (addr.offset - min_offset) as usize;
            let width = tag.data_type.byte_width();
            let value = tag
                .decode_s7_bytes(&buffer[relative..relative + width])
                .ok_or_else(|| anyhow!("点位 {} S7 原始数据解码失败", tag.id))?;
            out.push((tag.id.clone(), value));
        }
    } else {
        // 地址跨度过大时逐点读取，避免一次拉取过大的 DB 块。
        for tag in group {
            let addr = tag
                .s7
                .ok_or_else(|| anyhow!("点位 {} 缺少 s7 地址", tag.id))?;
            let width = tag.data_type.byte_width();
            let mut buffer = vec![0u8; width];
            client.ag_read(db, addr.offset, width as i32, &mut buffer)?;
            let value = tag
                .decode_s7_bytes(&buffer)
                .ok_or_else(|| anyhow!("点位 {} S7 原始数据解码失败", tag.id))?;
            out.push((tag.id.clone(), value));
        }
    }
    Ok(out)
}

#[async_trait]
impl ProtocolAdapter for S7Adapter {
    fn protocol_name(&self) -> &'static str {
        "s7"
    }

    async fn read(&mut self, tags: &[TagDef]) -> anyhow::Result<Vec<(String, f64)>> {
        let host = self.host.clone();
        let rack = self.rack;
        let slot = self.slot;
        let tags = tags.to_vec();
        let client_slot = self.client.clone();

        tokio::task::spawn_blocking(move || -> anyhow::Result<Vec<(String, f64)>> {
            let mut guard = client_slot
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());

            if guard.is_none() {
                let ip = resolve_host(&host)?;
                let mut opts = s7::tcp::Options::new(ip, rack, slot, s7::transport::Connection::PG);
                opts.read_timeout = Duration::from_secs(2);
                opts.write_timeout = Duration::from_secs(2);
                let transport = s7::tcp::Transport::connect(opts)?;
                *guard = Some(s7::client::Client::new(transport)?);
                tracing::info!(host = %host, "S7 常连接已建立");
            }

            let mut by_db: BTreeMap<i32, Vec<TagDef>> = BTreeMap::new();
            for tag in tags {
                let addr = tag
                    .s7
                    .ok_or_else(|| anyhow!("点位 {} 缺少 [tags.s7] 地址配置", tag.id))?;
                by_db.entry(addr.db).or_default().push(tag);
            }

            let result = {
                let client = guard.as_mut().expect("S7 client 已初始化");
                let mut out = Vec::new();
                let mut last_error = None;
                for (db, group) in by_db {
                    match read_group(client, db, &group) {
                        Ok(values) => out.extend(values),
                        Err(e) => {
                            tracing::warn!(db, error = %e, "S7 DB 块读取失败，跳过该块");
                            last_error = Some(e);
                        }
                    }
                }
                if out.is_empty() {
                    if let Some(e) = last_error {
                        Err(e)
                    } else {
                        Ok(out)
                    }
                } else {
                    Ok(out)
                }
            };

            if result.is_err() {
                // 读取失败通常意味着连接已不可用，下一轮重连。
                *guard = None;
            }
            result
        })
        .await?
    }
}
