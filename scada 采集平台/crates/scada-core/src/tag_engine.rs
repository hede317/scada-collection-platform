use crate::model::{Quality, TagDef, TagValue};
use std::collections::HashMap;
use std::sync::RwLock;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 实时点位表。
///
/// 设计取舍（MVP）：
/// - 点位数在几百以内时，`HashMap + RwLock` 足够；真正的 10 万点位级
///   应换成插槽数组 + 原子脏位（ForgeSCADA 的 TagStorage 是那个思路）。
/// - 读多写少：UI/API 读快照，采集器每秒写一轮。
pub struct TagEngine {
    defs: Vec<TagDef>,
    values: RwLock<HashMap<String, TagValue>>,
}

impl TagEngine {
    pub fn new(defs: Vec<TagDef>) -> Self {
        let now = now_ms();
        let mut values = HashMap::with_capacity(defs.len());
        for d in &defs {
            values.insert(
                d.id.clone(),
                TagValue {
                    id: d.id.clone(),
                    name: d.name.clone(),
                    unit: d.unit.clone(),
                    value: 0.0,
                    quality: Quality::Bad,
                    ts: now,
                    decimals: d.decimals,
                    group: d.group.clone(),
                    device_id: d.device_id.clone(),
                },
            );
        }
        Self {
            defs,
            values: RwLock::new(values),
        }
    }

    pub fn defs(&self) -> &[TagDef] {
        &self.defs
    }

    pub fn defs_of_device(&self, device_id: &str) -> Vec<TagDef> {
        self.defs
            .iter()
            .filter(|d| d.device_id == device_id)
            .cloned()
            .collect()
    }

    pub fn update(&self, id: &str, value: f64, quality: Quality, ts: i64) {
        if let Some(v) = self
            .values
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_mut(id)
        {
            v.value = value;
            v.quality = quality;
            v.ts = ts;
        }
    }

    /// 通信中断时把某台设备的点位置为 Bad。
    pub fn set_device_quality(&self, device_id: &str, quality: Quality) {
        let now = now_ms();
        for v in self
            .values
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .values_mut()
        {
            if v.device_id == device_id {
                v.quality = quality;
                v.ts = now;
            }
        }
    }

    /// 所有点位置为 Bad（兼容旧调用）。
    pub fn set_all_quality(&self, quality: Quality) {
        let now = now_ms();
        for v in self
            .values
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .values_mut()
        {
            v.quality = quality;
            v.ts = now;
        }
    }

    pub fn get(&self, id: &str) -> Option<TagValue> {
        self.values
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(id)
            .cloned()
    }

    pub fn snapshot(&self) -> Vec<TagValue> {
        let values = self
            .values
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.defs
            .iter()
            .filter_map(|d| values.get(&d.id).cloned())
            .collect()
    }

    pub fn value_map(&self) -> HashMap<String, TagValue> {
        self.values
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub fn count(&self) -> usize {
        self.defs.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::DataType;

    fn def(id: &str, register: u16) -> TagDef {
        TagDef {
            id: id.into(),
            name: id.into(),
            register,
            data_type: DataType::U16,
            ..Default::default()
        }
    }

    #[test]
    fn initial_quality_is_bad() {
        let e = TagEngine::new(vec![def("a", 0)]);
        let s = e.snapshot();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].quality, Quality::Bad);
        assert_eq!(s[0].device_id, "default");
    }

    #[test]
    fn update_and_snapshot_roundtrip() {
        let e = TagEngine::new(vec![def("a", 0), def("b", 1)]);
        e.update("a", 42.5, Quality::Good, 123);
        let s = e.snapshot();
        assert_eq!(s[0].value, 42.5);
        assert_eq!(s[0].quality, Quality::Good);
        assert_eq!(s[0].ts, 123);
        assert_eq!(s[1].quality, Quality::Bad);
    }

    #[test]
    fn decode_u16_with_scale_offset() {
        let mut d = def("a", 2);
        d.scale = 0.1;
        d.offset = -5.0;
        let regs = [100u16, 200, 550];
        assert!((d.decode(&regs, 0).unwrap() - 50.0).abs() < 1e-9);
    }

    #[test]
    fn decode_i16_negative() {
        let mut d = def("a", 0);
        d.data_type = DataType::I16;
        let regs = [0xFFECu16]; // -20
        assert_eq!(d.decode(&regs, 0).unwrap(), -20.0);
    }

    #[test]
    fn decode_u32_big_endian() {
        let mut d = def("a", 1);
        d.data_type = DataType::U32;
        let regs = [0u16, 0x0001, 0x86A0]; // 100000
        assert_eq!(d.decode(&regs, 0).unwrap(), 100000.0);
    }

    #[test]
    fn decode_f32() {
        let mut d = def("a", 0);
        d.data_type = DataType::F32;
        let bits = 25.5f32.to_bits();
        let regs = [(bits >> 16) as u16, (bits & 0xFFFF) as u16];
        assert!((d.decode(&regs, 0).unwrap() - 25.5).abs() < 1e-6);
    }

    #[test]
    fn decode_s7_bytes() {
        let mut d = def("a", 0);
        d.data_type = DataType::F32;
        d.scale = 2.0;
        let bytes = 12.5f32.to_be_bytes();
        assert!((d.decode_s7_bytes(&bytes).unwrap() - 25.0).abs() < 1e-6);
    }

    #[test]
    fn decode_rejects_non_finite_f32() {
        let mut d = def("a", 0);
        d.data_type = DataType::F32;
        let nan_bits = f32::NAN.to_bits();
        let regs = [(nan_bits >> 16) as u16, (nan_bits & 0xFFFF) as u16];
        assert!(d.decode(&regs, 0).is_none());
        assert!(d.decode_s7_bytes(&f32::INFINITY.to_be_bytes()).is_none());
    }

    #[test]
    fn defs_of_device_filters() {
        let mut a = def("a", 0);
        a.device_id = "d1".into();
        let mut b = def("b", 1);
        b.device_id = "d2".into();
        let e = TagEngine::new(vec![a, b]);
        assert_eq!(e.defs_of_device("d1").len(), 1);
        assert_eq!(e.defs_of_device("d2").len(), 1);
        assert_eq!(e.defs_of_device("d3").len(), 0);
    }

    #[test]
    fn set_device_quality_only_affects_device() {
        let mut a = def("a", 0);
        a.device_id = "d1".into();
        let mut b = def("b", 1);
        b.device_id = "d2".into();
        let e = TagEngine::new(vec![a, b]);
        e.update("a", 1.0, Quality::Good, 1);
        e.update("b", 2.0, Quality::Good, 1);
        e.set_device_quality("d1", Quality::Bad);
        assert_eq!(e.get("a").unwrap().quality, Quality::Bad);
        assert_eq!(e.get("b").unwrap().quality, Quality::Good);
    }
}
