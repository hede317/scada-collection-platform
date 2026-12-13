use crate::adapters::build_adapter;
use crate::config::DeviceConfig;
use crate::state::AppState;
use scada_core::{now_ms, Quality};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 单设备采集任务：每个设备独立 task，互不阻塞。
pub async fn run_device(state: Arc<AppState>, device: DeviceConfig) {
    let tags = state.tags.defs_of_device(&device.id);
    if tags.is_empty() {
        tracing::warn!(device = %device.id, "设备没有配置任何点位，跳过");
        return;
    }
    let poll_ms = device
        .poll_interval_ms
        .unwrap_or(state.config.collector.poll_interval_ms)
        .max(100);
    let mut adapter = match build_adapter(&device) {
        Ok(a) => a,
        Err(e) => {
            tracing::error!(device = %device.id, error = %e, "创建设备适配器失败");
            return;
        }
    };
    tracing::info!(
        device = %device.id,
        protocol = adapter.protocol_name(),
        tags = tags.len(),
        poll_ms,
        "设备采集任务已启动"
    );

    let mut ticker = tokio::time::interval(Duration::from_millis(poll_ms));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let base_backoff = state.config.collector.reconnect_delay_ms.max(500);
    let mut backoff_ms = base_backoff;
    loop {
        ticker.tick().await;
        match adapter.read(&tags).await {
            Ok(values) => {
                let ts = now_ms();
                let mut seen = std::collections::HashSet::with_capacity(values.len());
                for (id, value) in &values {
                    if value.is_finite() {
                        state.tags.update(id, *value, Quality::Good, ts);
                        seen.insert(id.as_str());
                    }
                }
                for tag in &tags {
                    if !seen.contains(tag.id.as_str()) {
                        state.tags.update(&tag.id, 0.0, Quality::Bad, ts);
                    }
                }
                state.mark_device_ok(&device.id);
                backoff_ms = base_backoff;
            }
            Err(e) => {
                tracing::warn!(device = %device.id, protocol = adapter.protocol_name(), error = %e, "设备采集失败");
                state.tags.set_device_quality(&device.id, Quality::Bad);
                state.mark_device_error(&device.id, e.to_string());
                tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
                backoff_ms = (backoff_ms.saturating_mul(2)).min(30_000);
            }
        }
    }
}

/// 全局报警评估 + 历史采样。所有设备共享，每采集周期跑一次。
pub async fn run_alarm_loop(state: Arc<AppState>) {
    let interval_ms = state.config.collector.poll_interval_ms.max(200);
    let mut ticker = tokio::time::interval(Duration::from_millis(interval_ms));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last_history = Instant::now() - Duration::from_secs(3600);

    loop {
        ticker.tick().await;
        let ts = now_ms();

        let events = {
            let mut alarms = state
                .alarms
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let values = state.tags.value_map();
            let (_, events) = alarms.evaluate(&values, ts);
            events
        };

        for event in &events {
            if let Err(e) = state.historian.append_alarm_event(event).await {
                tracing::error!(error = %e, "报警事件写库失败");
            }
            state.notifier.notify(event);
            tracing::warn!(
                alarm = %event.alarm_id,
                level = %event.level.as_str(),
                state = %event.state,
                message = %event.message,
                "报警事件"
            );
        }

        if last_history.elapsed()
            >= Duration::from_millis(state.config.historian.sample_interval_ms)
        {
            let values = state.tags.snapshot();
            match state.historian.append_samples(&values).await {
                Ok(n) => {
                    state
                        .history_points
                        .fetch_add(n as i64, std::sync::atomic::Ordering::Relaxed);
                }
                Err(e) => tracing::error!(error = %e, "历史样本写库失败"),
            }
            last_history = Instant::now();
        }
    }
}
