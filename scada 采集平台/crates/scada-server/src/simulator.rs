use scada_core::model::{DataType, TagDef};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// 内置 Modbus TCP 模拟器（演示模式用）。
///
/// 数据由每个点位自己的 `[tags.sim]` 参数生成，所以任意场景配置
/// （水处理、光伏储能、柴发微电网、大棚、制造业）都能直接演示。
pub async fn run(bind_addr: &str, tags: Vec<TagDef>) -> anyhow::Result<()> {
    let register_count = tags
        .iter()
        .map(|t| t.register as usize + t.width() as usize)
        .max()
        .unwrap_or(1)
        .max(1);
    let regs: Arc<RwLock<Vec<u16>>> = Arc::new(RwLock::new(vec![0u16; register_count]));
    tokio::spawn(data_generator(regs.clone(), tags));

    let listener = TcpListener::bind(bind_addr).await?;
    tracing::info!(%bind_addr, registers = register_count, "内置 Modbus TCP 模拟器已启动");

    loop {
        let (stream, peer) = listener.accept().await?;
        let regs = regs.clone();
        tokio::spawn(async move {
            if let Err(e) = handle_client(stream, regs).await {
                tracing::debug!(%peer, error = %e, "模拟器客户端断开");
            }
        });
    }
}

async fn handle_client(mut stream: TcpStream, regs: Arc<RwLock<Vec<u16>>>) -> anyhow::Result<()> {
    let mut header = [0u8; 7];
    loop {
        stream.read_exact(&mut header).await?;
        let tid = u16::from_be_bytes([header[0], header[1]]);
        let pid = u16::from_be_bytes([header[2], header[3]]);
        let len = u16::from_be_bytes([header[4], header[5]]) as usize;
        let unit = header[6];
        if pid != 0 || !(2..=260).contains(&len) {
            anyhow::bail!("非法 MBAP 请求头");
        }
        let mut pdu = vec![0u8; len - 1];
        stream.read_exact(&mut pdu).await?;

        let fc = pdu[0];
        let response = match fc {
            3 | 4 => {
                if pdu.len() < 5 {
                    exception(fc, 3)
                } else {
                    let start = u16::from_be_bytes([pdu[1], pdu[2]]) as usize;
                    let qty = u16::from_be_bytes([pdu[3], pdu[4]]) as usize;
                    if qty == 0 || qty > 125 {
                        exception(fc, 3)
                    } else {
                        let regs = regs.read().unwrap_or_else(|poisoned| poisoned.into_inner());
                        if start + qty > regs.len() {
                            exception(fc, 2)
                        } else {
                            let mut resp = Vec::with_capacity(2 + qty * 2);
                            resp.push(fc);
                            resp.push((qty * 2) as u8);
                            for r in &regs[start..start + qty] {
                                resp.extend_from_slice(&r.to_be_bytes());
                            }
                            resp
                        }
                    }
                }
            }
            _ => exception(fc, 1), // 只读模拟器，拒绝写功能码
        };

        let mut frame = Vec::with_capacity(7 + response.len());
        frame.extend_from_slice(&tid.to_be_bytes());
        frame.extend_from_slice(&0u16.to_be_bytes());
        frame.extend_from_slice(&((response.len() + 1) as u16).to_be_bytes());
        frame.push(unit);
        frame.extend_from_slice(&response);
        stream.write_all(&frame).await?;
    }
}

fn exception(fc: u8, code: u8) -> Vec<u8> {
    vec![fc | 0x80, code]
}

/// 按 [tags.sim] 生成平滑变化的工艺数据。
async fn data_generator(regs: Arc<RwLock<Vec<u16>>>, tags: Vec<TagDef>) {
    let start = Instant::now();
    let mut ticker = tokio::time::interval(Duration::from_millis(500));
    loop {
        ticker.tick().await;
        let t = start.elapsed().as_secs_f64();
        let mut r = regs
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for tag in &tags {
            let Some(sim) = &tag.sim else {
                continue;
            };
            let mut value = sim.base
                + sim.amplitude
                    * (std::f64::consts::TAU * (t / sim.period_s.max(1.0)) + sim.phase).sin()
                + sim.noise * (t * 2.7 + sim.phase).sin();
            if let Some(min) = sim.min {
                value = value.max(min);
            }
            if let Some(max) = sim.max {
                value = value.min(max);
            }
            encode_value(&mut r, tag, value);
        }
    }
}

fn encode_value(regs: &mut [u16], tag: &TagDef, value: f64) {
    let scaled = if tag.scale.abs() < f64::EPSILON {
        0.0
    } else {
        (value - tag.offset) / tag.scale
    };
    match tag.data_type {
        DataType::U16 => {
            if let Some(slot) = regs.get_mut(tag.register as usize) {
                *slot = scaled.round().clamp(0.0, u16::MAX as f64) as u16;
            }
        }
        DataType::I16 => {
            if let Some(slot) = regs.get_mut(tag.register as usize) {
                *slot = (scaled.round().clamp(i16::MIN as f64, i16::MAX as f64) as i16) as u16;
            }
        }
        DataType::U32 => {
            let v = scaled.round().clamp(0.0, u32::MAX as f64) as u32;
            let idx = tag.register as usize;
            if idx + 1 < regs.len() {
                regs[idx] = (v >> 16) as u16;
                regs[idx + 1] = (v & 0xFFFF) as u16;
            }
        }
        DataType::F32 => {
            let v = (scaled as f32).to_bits();
            let idx = tag.register as usize;
            if idx + 1 < regs.len() {
                regs[idx] = (v >> 16) as u16;
                regs[idx + 1] = (v & 0xFFFF) as u16;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_f32_preserves_fractional_precision() {
        let tag = TagDef {
            id: "ph".into(),
            name: "pH".into(),
            register: 0,
            data_type: DataType::F32,
            scale: 1.0,
            ..Default::default()
        };
        let mut regs = [0u16; 2];
        encode_value(&mut regs, &tag, 7.25);
        let decoded = tag.decode(&regs, 0).unwrap();
        assert!((decoded - 7.25).abs() < 1e-5);
    }
}
