use crate::config::{WebhookConfig, WebhookKind};
use scada_core::{AlarmEvent, AlarmLevel};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;

/// 报警 Webhook 通知器。
///
/// 支持两种目标：
/// - `generic`：任意 HTTP endpoint（Windmill Webhook 等），发送完整事件 JSON
/// - `feishu`：飞书自定义机器人 text 消息格式
pub struct Notifier {
    client: reqwest::Client,
    hooks: Vec<WebhookConfig>,
    /// 防止报警风暴打满连接池：最多 16 个并发 HTTP 发送。
    semaphore: Arc<Semaphore>,
}

impl Notifier {
    pub fn new(hooks: Vec<WebhookConfig>) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(8))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            client,
            hooks,
            semaphore: Arc::new(Semaphore::new(16)),
        }
    }

    /// 非阻塞发送：采集循环不等待任何 Webhook。
    pub fn notify(&self, event: &AlarmEvent) {
        for hook in &self.hooks {
            if !hook.enabled || event.level < hook.min_level {
                continue;
            }
            let permit = match self.semaphore.clone().try_acquire_owned() {
                Ok(permit) => permit,
                Err(_) => {
                    tracing::warn!(hook = %hook.name, "Webhook 并发已达上限，丢弃本次通知");
                    continue;
                }
            };
            let client = self.client.clone();
            let hook = hook.clone();
            let event = event.clone();
            tokio::spawn(async move {
                let _permit = permit;
                let payload = match hook.kind {
                    WebhookKind::Generic => serde_json::json!({
                        "source": "rust-scada",
                        "type": "alarm",
                        "event": event,
                    }),
                    WebhookKind::Feishu => {
                        let level = match event.level {
                            AlarmLevel::Info => "提示",
                            AlarmLevel::Warning => "警告",
                            AlarmLevel::Critical => "严重",
                        };
                        serde_json::json!({
                            "msg_type": "text",
                            "content": {
                                "text": format!(
                                    "【SCADA·{}】{}\n状态: {}\n当前值: {}\n时间: {}",
                                    level, event.message, event.state, event.value, event.ts
                                )
                            }
                        })
                    }
                };

                match client.post(&hook.url).json(&payload).send().await {
                    Ok(resp) if resp.status().is_success() => {
                        tracing::info!(hook = %hook.name, alarm = %event.alarm_id, "Webhook 已发送");
                    }
                    Ok(resp) => {
                        tracing::warn!(hook = %hook.name, status = %resp.status(), "Webhook 返回非 2xx");
                    }
                    Err(e) => {
                        tracing::warn!(hook = %hook.name, error = %e, "Webhook 发送失败");
                    }
                }
            });
        }
    }
}
