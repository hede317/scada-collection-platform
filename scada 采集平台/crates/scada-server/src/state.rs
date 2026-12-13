use crate::config::Config;
use crate::notifier::Notifier;
use crate::store::HistorianStore;
use scada_core::{AlarmEngine, TagEngine};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Serialize)]
pub struct DeviceStatus {
    pub id: String,
    pub name: String,
    pub protocol: String,
    pub online: bool,
    pub last_ok: Option<i64>,
    pub last_error: Option<String>,
}

pub struct AppState {
    pub config: Config,
    pub tags: Arc<TagEngine>,
    pub alarms: Mutex<AlarmEngine>,
    pub historian: Arc<HistorianStore>,
    pub notifier: Arc<Notifier>,
    pub devices: Mutex<HashMap<String, DeviceStatus>>,
    pub started_at: i64,
    pub history_points: AtomicI64,
}

impl AppState {
    pub fn new(
        config: Config,
        tags: Arc<TagEngine>,
        alarms: Mutex<AlarmEngine>,
        historian: Arc<HistorianStore>,
        notifier: Arc<Notifier>,
    ) -> Self {
        let devices = config
            .effective_devices()
            .into_iter()
            .map(|d| {
                let protocol = d.protocol.as_str().to_string();
                (
                    d.id.clone(),
                    DeviceStatus {
                        id: d.id,
                        name: d.name,
                        protocol,
                        online: false,
                        last_ok: None,
                        last_error: None,
                    },
                )
            })
            .collect();
        Self {
            config,
            tags,
            alarms,
            historian,
            notifier,
            devices: Mutex::new(devices),
            started_at: scada_core::now_ms(),
            history_points: AtomicI64::new(0),
        }
    }

    pub fn mark_device_ok(&self, device_id: &str) {
        if let Some(d) = self
            .devices
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_mut(device_id)
        {
            d.online = true;
            d.last_ok = Some(scada_core::now_ms());
            d.last_error = None;
        }
    }

    pub fn mark_device_error(&self, device_id: &str, error: String) {
        if let Some(d) = self
            .devices
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_mut(device_id)
        {
            d.online = false;
            d.last_error = Some(error);
        }
    }

    pub fn device_statuses(&self) -> Vec<DeviceStatus> {
        let mut devices: Vec<DeviceStatus> = self
            .devices
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .values()
            .cloned()
            .collect();
        devices.sort_by(|a, b| a.id.cmp(&b.id));
        devices
    }

    pub fn uptime_sec(&self) -> i64 {
        (scada_core::now_ms() - self.started_at) / 1000
    }

    pub fn history_points(&self) -> i64 {
        self.history_points.load(Ordering::Relaxed)
    }

    pub fn collector_online(&self) -> bool {
        self.devices
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .values()
            .any(|d| d.online)
    }
}
