use crate::state::AppState;
use rumqttc::{AsyncClient, MqttOptions, QoS};
use std::sync::Arc;
use std::time::Duration;

/// JetLinks MQTT 上报。
///
/// 按 JetLinks 官方设备接入协议，主题默认：
/// `/{product_id}/{device_id}/properties/report`
/// 报文：`{"properties": {"tag_id": value}}`
pub fn spawn(state: Arc<AppState>) {
    let cfg = state.config.jetlinks.clone();
    if !cfg.enabled {
        tracing::info!("JetLinks 上报未启用");
        return;
    }
    if cfg.product_id.is_empty() {
        tracing::warn!("JetLinks 已启用但 product_id 为空，跳过上报");
        return;
    }

    let mut opts = MqttOptions::new(&cfg.client_id, &cfg.host, cfg.port);
    opts.set_keep_alive(Duration::from_secs(30));
    if !cfg.username.is_empty() {
        opts.set_credentials(&cfg.username, &cfg.password);
    }
    let (client, mut eventloop) = AsyncClient::new(opts, 100);

    // 事件循环：断线重连由 rumqttc 自身负责。
    tokio::spawn(async move {
        loop {
            if let Err(e) = eventloop.poll().await {
                tracing::warn!(error = %e, "JetLinks MQTT 事件循环异常，5s 后重试");
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        }
    });

    let topic = cfg
        .topic
        .replace("{product_id}", &cfg.product_id)
        .replace("{device_id}", &cfg.device_id);
    let interval_ms = cfg.publish_interval_ms.max(1000);
    tracing::info!(
        host = %cfg.host,
        port = cfg.port,
        topic = %topic,
        interval_ms,
        "JetLinks MQTT 上报已启动"
    );

    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_millis(interval_ms));
        loop {
            ticker.tick().await;
            let tags = state.tags.snapshot();
            let mut properties = serde_json::Map::new();
            for tag in tags {
                if tag.quality != scada_core::Quality::Good || !tag.value.is_finite() {
                    continue;
                }
                let decimals = tag.decimals.min(10);
                let factor = 10f64.powi(decimals as i32);
                let mut rounded = (tag.value * factor).round() / factor;
                if rounded == 0.0 {
                    rounded = 0.0; // 避免 JSON 出现 -0.0
                }
                properties.insert(tag.id, serde_json::json!(rounded));
            }
            if properties.is_empty() {
                continue;
            }
            let payload = serde_json::json!({ "properties": properties }).to_string();
            match tokio::time::timeout(
                Duration::from_secs(2),
                client.publish(&topic, QoS::AtLeastOnce, false, payload),
            )
            .await
            {
                Ok(Ok(())) => {}
                Ok(Err(e)) => tracing::warn!(error = %e, "JetLinks MQTT 发布失败"),
                Err(_) => tracing::warn!("JetLinks MQTT 发布超时，跳过本轮"),
            }
        }
    });
}
