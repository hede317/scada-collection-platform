use super::ProtocolAdapter;
use crate::config::DeviceConfig;
use async_trait::async_trait;
use scada_core::model::{RegisterKind, TagDef};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// 极简 Modbus TCP 客户端（FC3 读保持寄存器 / FC4 读输入寄存器）。
///
/// 只实现"读"，从协议层保证网关不会向 PLC 写任何东西——
/// 这对应工业 AI 场景的安全铁律：AI/监控只读，控制留在 PLC。
pub struct ModbusTcpClient {
    stream: TcpStream,
    transaction_id: u16,
}

impl ModbusTcpClient {
    pub async fn connect(addr: &str, timeout: Duration) -> anyhow::Result<Self> {
        let stream = tokio::time::timeout(timeout, TcpStream::connect(addr)).await??;
        stream.set_nodelay(true)?;
        Ok(Self {
            stream,
            transaction_id: 0,
        })
    }

    pub async fn read_registers(
        &mut self,
        unit_id: u8,
        kind: RegisterKind,
        start: u16,
        quantity: u16,
    ) -> anyhow::Result<Vec<u16>> {
        let fc: u8 = if kind == RegisterKind::Holding { 3 } else { 4 };
        self.transaction_id = self.transaction_id.wrapping_add(1);
        let tid = self.transaction_id;

        let mut req = Vec::with_capacity(12);
        req.extend_from_slice(&tid.to_be_bytes());
        req.extend_from_slice(&0u16.to_be_bytes());
        req.extend_from_slice(&6u16.to_be_bytes());
        req.push(unit_id);
        req.push(fc);
        req.extend_from_slice(&start.to_be_bytes());
        req.extend_from_slice(&quantity.to_be_bytes());
        self.stream.write_all(&req).await?;

        let mut header = [0u8; 7];
        tokio::time::timeout(Duration::from_secs(3), self.stream.read_exact(&mut header)).await??;
        let resp_tid = u16::from_be_bytes([header[0], header[1]]);
        if resp_tid != tid {
            anyhow::bail!("Modbus TID 不匹配: 期望 {}，收到 {}", tid, resp_tid);
        }
        let pid = u16::from_be_bytes([header[2], header[3]]);
        let len = u16::from_be_bytes([header[4], header[5]]) as usize;
        if pid != 0 || !(2..=260).contains(&len) {
            anyhow::bail!("非法 MBAP 响应头");
        }

        let mut pdu = vec![0u8; len - 1];
        tokio::time::timeout(Duration::from_secs(3), self.stream.read_exact(&mut pdu)).await??;

        if pdu[0] & 0x80 != 0 {
            anyhow::bail!(
                "Modbus 异常响应，异常码 {}",
                pdu.get(1).copied().unwrap_or(0)
            );
        }
        if pdu[0] != fc {
            anyhow::bail!("功能码不匹配: 期望 {}，收到 {}", fc, pdu[0]);
        }
        let byte_count = *pdu.get(1).ok_or_else(|| anyhow::anyhow!("响应 PDU 过短"))? as usize;
        if !validate_register_payload(quantity, byte_count, pdu.len()) {
            anyhow::bail!(
                "Modbus 响应字节数异常: 期望 {} 字节，实际 byte_count={}，PDU 长度={}",
                quantity as usize * 2,
                byte_count,
                pdu.len()
            );
        }
        let mut regs = Vec::with_capacity(byte_count / 2);
        for chunk in pdu[2..2 + byte_count].chunks_exact(2) {
            regs.push(u16::from_be_bytes([chunk[0], chunk[1]]));
        }
        Ok(regs)
    }
}

/// 校验 Modbus 读寄存器响应：byte_count 必须严格等于 quantity*2，且 PDU 不能有尾随脏字节。
fn validate_register_payload(quantity: u16, byte_count: usize, pdu_len: usize) -> bool {
    byte_count == quantity as usize * 2 && pdu_len == 2 + byte_count
}

const MAX_MODBUS_REGS: u16 = 125;

/// 按寄存器地址切分成多个连续窗口，每个窗口不超过 Modbus 单次读取上限 (125)。
fn split_register_spans(defs: &[&TagDef]) -> Vec<(u16, u16, Vec<TagDef>)> {
    if defs.is_empty() {
        return Vec::new();
    }
    let mut sorted: Vec<TagDef> = defs.iter().map(|t| (*t).clone()).collect();
    sorted.sort_by_key(|t| t.register);

    let mut windows: Vec<(u16, u16, Vec<TagDef>)> = Vec::new();
    for tag in sorted {
        let tag_start = tag.register;
        let tag_end = tag.register.saturating_add(tag.width());
        if tag_end - tag_start > MAX_MODBUS_REGS {
            continue;
        }
        if let Some((w_start, w_end, list)) = windows.last_mut() {
            let new_end = (*w_end).max(tag_end);
            if new_end - *w_start <= MAX_MODBUS_REGS {
                *w_end = new_end;
                list.push(tag);
                continue;
            }
        }
        windows.push((tag_start, tag_end, vec![tag]));
    }
    windows
}

pub struct ModbusAdapter {
    host: String,
    port: u16,
    unit_id: u8,
    client: Option<ModbusTcpClient>,
}

impl ModbusAdapter {
    pub fn new(device: &DeviceConfig) -> Self {
        Self {
            host: device.host.clone(),
            port: device.port,
            unit_id: device.unit_id,
            client: None,
        }
    }

    async fn ensure_client(&mut self) -> anyhow::Result<&mut ModbusTcpClient> {
        if self.client.is_none() {
            let addr = format!("{}:{}", self.host, self.port);
            let client = ModbusTcpClient::connect(&addr, Duration::from_millis(1500)).await?;
            tracing::info!(%addr, "Modbus TCP 已连接");
            self.client = Some(client);
        }
        Ok(self.client.as_mut().unwrap())
    }
}

#[async_trait]
impl ProtocolAdapter for ModbusAdapter {
    fn protocol_name(&self) -> &'static str {
        "modbus_tcp"
    }

    async fn read(&mut self, tags: &[TagDef]) -> anyhow::Result<Vec<(String, f64)>> {
        let unit_id = self.unit_id;
        let mut out = Vec::new();
        let mut last_error: Option<anyhow::Error> = None;

        // 按寄存器区（holding/input）分组读取，超长或稀疏寄存器自动分窗口。
        for kind in [RegisterKind::Holding, RegisterKind::Input] {
            let group: Vec<&TagDef> = tags.iter().filter(|t| t.kind == kind).collect();
            for (start, end, window_tags) in split_register_spans(&group) {
                let quantity = end - start;
                let result = match self.ensure_client().await {
                    Ok(client) => client.read_registers(unit_id, kind, start, quantity).await,
                    Err(e) => Err(e),
                };
                match result {
                    Ok(regs) => {
                        for tag in &window_tags {
                            if let Some(v) = tag.decode(&regs, start) {
                                out.push((tag.id.clone(), v));
                            }
                        }
                    }
                    Err(e) => {
                        // 单个窗口的 Modbus 异常（如 Illegal Data Address）不应该
                        // 丢弃其他窗口已经读到的数据；缺失点由 collector 置 Bad。
                        tracing::warn!(
                            start,
                            quantity,
                            kind = ?kind,
                            error = %e,
                            "Modbus 寄存器窗口读取失败，跳过该窗口"
                        );
                        self.client = None;
                        last_error = Some(e);
                    }
                }
            }
        }
        if out.is_empty() {
            if let Some(e) = last_error {
                return Err(e);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use scada_core::model::DataType;

    fn def(register: u16, data_type: DataType) -> TagDef {
        TagDef {
            id: format!("t_{register}"),
            name: "t".into(),
            register,
            data_type,
            ..Default::default()
        }
    }

    #[test]
    fn span_covers_all_defs() {
        let defs = [
            def(2, DataType::U16),
            def(5, DataType::U32),
            def(8, DataType::U16),
        ];
        let refs: Vec<&TagDef> = defs.iter().collect();
        let spans = split_register_spans(&refs);
        assert_eq!(spans.len(), 1);
        assert_eq!((spans[0].0, spans[0].1), (2, 9));
    }

    #[test]
    fn span_splits_when_exceeding_125() {
        let defs = [
            def(0, DataType::U16),
            def(10, DataType::U16),
            def(200, DataType::U32),
        ];
        let refs: Vec<&TagDef> = defs.iter().collect();
        let spans = split_register_spans(&refs);
        assert_eq!(spans.len(), 2);
        assert_eq!((spans[0].0, spans[0].1), (0, 11));
        assert_eq!((spans[1].0, spans[1].1), (200, 202));
    }

    #[test]
    fn span_of_empty_is_safe() {
        assert_eq!(split_register_spans(&[]).len(), 0);
    }

    #[test]
    fn validate_register_payload_rejects_truncated_or_trailing_bytes() {
        assert!(validate_register_payload(2, 4, 6));
        assert!(!validate_register_payload(2, 2, 4)); // 少一个寄存器
        assert!(!validate_register_payload(2, 4, 7)); // 尾随脏字节
        assert!(!validate_register_payload(2, 6, 8)); // 多返回寄存器
    }
}
