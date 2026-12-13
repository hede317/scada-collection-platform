use crate::model::*;
use crate::tag_engine::now_ms;
use std::collections::HashMap;

#[derive(Debug, Clone)]
struct RuleState {
    rule: AlarmRule,
    /// 条件当前是否成立（已过延时确认）
    active: bool,
    /// 当前激活周期内是否已被操作员确认
    acked: bool,
    /// 条件开始成立的时刻（用于 delay 过滤）
    pending_since: Option<i64>,
    active_since: Option<i64>,
    last_change: i64,
    last_value: f64,
    /// 已恢复但操作员还没确认
    cleared_unacked: bool,
    last_message: String,
}

/// ISA-18.2 简化版报警引擎。
///
/// 状态迁移：
/// ```text
/// Normal --条件持续 delay_ms--> ActiveUnacked --ack--> ActiveAcked
/// ActiveUnacked/ActiveAcked --越过回差--> ClearedUnacked --ack--> Normal
/// ActiveAcked --越过回差--> Normal
/// ```
pub struct AlarmEngine {
    states: Vec<RuleState>,
}

impl AlarmEngine {
    pub fn new(rules: Vec<AlarmRule>) -> Self {
        let now = now_ms();
        Self {
            states: rules
                .into_iter()
                .map(|rule| RuleState {
                    rule,
                    active: false,
                    acked: true,
                    pending_since: None,
                    active_since: None,
                    last_change: now,
                    last_value: f64::NAN,
                    cleared_unacked: false,
                    last_message: String::new(),
                })
                .collect(),
        }
    }

    /// 评估一轮。返回 (全量快照, 新事件)。
    pub fn evaluate(
        &mut self,
        values: &HashMap<String, TagValue>,
        now: i64,
    ) -> (Vec<AlarmSnapshot>, Vec<AlarmEvent>) {
        let mut events = Vec::new();

        for st in &mut self.states {
            let Some(tv) = values.get(&st.rule.tag_id) else {
                continue;
            };
            // 质量不好时冻结报警状态，同时清掉待确认延时，避免恢复通信后跳过延时误报。
            if tv.quality != Quality::Good {
                st.pending_since = None;
                continue;
            }
            let v = tv.value;
            st.last_value = v;
            st.last_message = build_message(&st.rule, tv, v);

            if !st.active {
                let trigger = if st.rule.condition.is_high() {
                    v > st.rule.threshold
                } else {
                    v < st.rule.threshold
                };

                if trigger {
                    let since = *st.pending_since.get_or_insert(now);
                    if now - since >= st.rule.delay_ms as i64 {
                        st.active = true;
                        st.acked = false;
                        st.active_since = Some(now);
                        st.last_change = now;
                        st.pending_since = None;
                        st.cleared_unacked = false;
                        events.push(AlarmEvent {
                            alarm_id: st.rule.id.clone(),
                            tag_id: st.rule.tag_id.clone(),
                            level: st.rule.level,
                            message: st.last_message.clone(),
                            value: v,
                            state: "ACTIVATED".into(),
                            ts: now,
                        });
                    }
                } else {
                    st.pending_since = None;
                }
            } else {
                // 已激活：恢复必须越过回差，避免阈值附近反复抖动。
                let recovered = if st.rule.condition.is_high() {
                    v <= st.rule.threshold - st.rule.deadband
                } else {
                    v >= st.rule.threshold + st.rule.deadband
                };
                if recovered {
                    st.active = false;
                    st.active_since = None;
                    st.last_change = now;
                    st.cleared_unacked = !st.acked;
                    events.push(AlarmEvent {
                        alarm_id: st.rule.id.clone(),
                        tag_id: st.rule.tag_id.clone(),
                        level: st.rule.level,
                        message: st.last_message.clone(),
                        value: v,
                        state: "CLEARED".into(),
                        ts: now,
                    });
                }
            }
        }

        (self.snapshot(), events)
    }

    /// 操作员确认。返回是否真的发生了状态变化。
    pub fn ack(&mut self, alarm_id: &str, now: i64) -> bool {
        self.ack_with_event(alarm_id, now).is_some()
    }

    /// 操作员确认并返回待落库的 ACKED 事件。
    pub fn ack_with_event(&mut self, alarm_id: &str, now: i64) -> Option<AlarmEvent> {
        for st in &mut self.states {
            if st.rule.id != alarm_id {
                continue;
            }
            let changed = if st.active && !st.acked {
                st.acked = true;
                st.last_change = now;
                true
            } else if !st.active && st.cleared_unacked {
                st.cleared_unacked = false;
                st.acked = true;
                st.last_change = now;
                true
            } else {
                false
            };
            if changed {
                let message = if st.last_message.is_empty() {
                    format!("{}：操作员已确认", st.rule.name)
                } else {
                    st.last_message.clone()
                };
                return Some(AlarmEvent {
                    alarm_id: st.rule.id.clone(),
                    tag_id: st.rule.tag_id.clone(),
                    level: st.rule.level,
                    message,
                    value: if st.last_value.is_finite() {
                        st.last_value
                    } else {
                        0.0
                    },
                    state: "ACKED".into(),
                    ts: now,
                });
            }
        }
        None
    }

    pub fn snapshot(&self) -> Vec<AlarmSnapshot> {
        self.states
            .iter()
            .map(|st| {
                let state = if st.active && !st.acked {
                    AlarmState::ActiveUnacked
                } else if st.active && st.acked {
                    AlarmState::ActiveAcked
                } else if st.cleared_unacked {
                    AlarmState::ClearedUnacked
                } else {
                    AlarmState::Normal
                };
                AlarmSnapshot {
                    id: st.rule.id.clone(),
                    tag_id: st.rule.tag_id.clone(),
                    name: st.rule.name.clone(),
                    level: st.rule.level,
                    condition: st.rule.condition,
                    threshold: st.rule.threshold,
                    value: st.last_value.is_finite().then_some(st.last_value),
                    state,
                    active: st.active,
                    acked: st.acked,
                    active_since: st.active_since,
                    last_change: st.last_change,
                    message: st.last_message.clone(),
                }
            })
            .collect()
    }

    pub fn active_count(&self) -> usize {
        self.states.iter().filter(|s| s.active).count()
    }

    /// 是否存在指定报警 ID（用于 API 区分 404 与“无可确认状态”）。
    pub fn has_alarm(&self, alarm_id: &str) -> bool {
        self.states.iter().any(|s| s.rule.id == alarm_id)
    }
}

fn build_message(rule: &AlarmRule, tag: &TagValue, value: f64) -> String {
    let dir = if rule.condition.is_high() {
        "高于"
    } else {
        "低于"
    };
    let d = tag.decimals as usize;
    format!(
        "{}：当前值 {:.*}{}，{}阈值 {:.*}{}",
        rule.name, d, value, tag.unit, dir, d, rule.threshold, tag.unit
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(id: &str) -> AlarmRule {
        AlarmRule {
            id: id.into(),
            tag_id: "t".into(),
            name: "测试报警".into(),
            level: AlarmLevel::Warning,
            condition: AlarmCondition::High,
            threshold: 80.0,
            delay_ms: 1000,
            deadband: 2.0,
        }
    }

    fn tags(v: f64, q: Quality) -> HashMap<String, TagValue> {
        let mut m = HashMap::new();
        m.insert(
            "t".to_string(),
            TagValue {
                id: "t".into(),
                name: "T".into(),
                unit: "%".into(),
                value: v,
                quality: q,
                ts: 0,
                decimals: 1,
                group: String::new(),
                device_id: "default".into(),
            },
        );
        m
    }

    #[test]
    fn delay_filters_short_spike() {
        let mut e = AlarmEngine::new(vec![rule("a1")]);
        let (s, ev) = e.evaluate(&tags(90.0, Quality::Good), 0);
        assert!(ev.is_empty());
        assert!(!s[0].active);
        let (s, ev) = e.evaluate(&tags(90.0, Quality::Good), 500);
        assert!(ev.is_empty());
        assert!(!s[0].active);
        let (s, ev) = e.evaluate(&tags(90.0, Quality::Good), 1000);
        assert_eq!(ev.len(), 1);
        assert!(s[0].active);
        assert_eq!(s[0].state, AlarmState::ActiveUnacked);
    }

    #[test]
    fn deadband_prevents_chattering() {
        let mut e = AlarmEngine::new(vec![rule("a1")]);
        e.evaluate(&tags(90.0, Quality::Good), 0);
        e.evaluate(&tags(90.0, Quality::Good), 1000); // active
                                                      // 回落到 79（低于阈值但仍在死区内）不应恢复
        let (s, _) = e.evaluate(&tags(79.0, Quality::Good), 2000);
        assert!(s[0].active);
        // 跌破 78 才恢复
        let (s, ev) = e.evaluate(&tags(77.9, Quality::Good), 3000);
        assert!(!s[0].active);
        assert!(ev.iter().any(|x| x.state == "CLEARED"));
    }

    #[test]
    fn ack_flow() {
        let mut e = AlarmEngine::new(vec![rule("a1")]);
        e.evaluate(&tags(90.0, Quality::Good), 0);
        e.evaluate(&tags(90.0, Quality::Good), 1000);
        let ev = e.ack_with_event("a1", 1100).unwrap();
        assert_eq!(ev.state, "ACKED");
        let s = e.snapshot();
        assert_eq!(s[0].state, AlarmState::ActiveAcked);
        assert!(!e.ack("a1", 1200));
    }

    #[test]
    fn cleared_unacked_can_be_acked_to_normal() {
        let mut e = AlarmEngine::new(vec![rule("a1")]);
        e.evaluate(&tags(90.0, Quality::Good), 0);
        e.evaluate(&tags(90.0, Quality::Good), 1000);
        e.evaluate(&tags(70.0, Quality::Good), 2000);
        let s = e.snapshot();
        assert_eq!(s[0].state, AlarmState::ClearedUnacked);
        let ev = e.ack_with_event("a1", 2100).unwrap();
        assert_eq!(ev.state, "ACKED");
        assert_eq!(e.snapshot()[0].state, AlarmState::Normal);
    }

    #[test]
    fn bad_quality_freezes_state() {
        let mut e = AlarmEngine::new(vec![rule("a1")]);
        e.evaluate(&tags(90.0, Quality::Good), 0);
        let (s, _) = e.evaluate(&tags(99.0, Quality::Bad), 5000);
        assert!(!s[0].active);
        // 恢复 Good 后应重新计时 delay_ms，不会立刻误触发
        let (s, _) = e.evaluate(&tags(90.0, Quality::Good), 5100);
        assert!(!s[0].active);
    }

    #[test]
    fn low_alarm_direction() {
        let mut r = rule("a2");
        r.condition = AlarmCondition::Low;
        r.threshold = 30.0;
        r.delay_ms = 0;
        r.deadband = 2.0;
        let mut e = AlarmEngine::new(vec![r]);
        let (s, _) = e.evaluate(&tags(29.0, Quality::Good), 0);
        assert!(s[0].active);
        // 回升到 31 但在死区内
        let (s, _) = e.evaluate(&tags(31.0, Quality::Good), 1000);
        assert!(s[0].active);
        let (s, _) = e.evaluate(&tags(32.1, Quality::Good), 2000);
        assert!(!s[0].active);
    }
}
