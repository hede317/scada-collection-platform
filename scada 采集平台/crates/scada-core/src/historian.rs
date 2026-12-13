use crate::model::{AlarmEvent, Quality, TagValue};
use rusqlite::{params, Connection};
use serde::Serialize;
use std::path::Path;
use std::sync::Mutex;

#[derive(Debug, Clone, Serialize)]
pub struct Sample {
    pub ts: i64,
    pub value: f64,
    pub quality: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct AlarmEventRow {
    pub id: i64,
    pub alarm_id: String,
    pub tag_id: String,
    pub level: String,
    pub message: String,
    pub value: f64,
    pub state: String,
    pub ts: i64,
}

/// SQLite 历史库。
///
/// MVP 用单文件 SQLite（WAL）+ 同步写入，适合单机边缘网关
/// （几千点位 / 1 秒采样）。更大规模时应切换 TimescaleDB/TDengine。
pub struct Historian {
    conn: Mutex<Connection>,
}

impl Historian {
    pub fn open(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let conn = Connection::open(path)?;
        Self::init(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn open_in_memory() -> anyhow::Result<Self> {
        let conn = Connection::open_in_memory()?;
        Self::init(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    fn init(conn: &Connection) -> anyhow::Result<()> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS samples (
                tag_id  TEXT    NOT NULL,
                ts      INTEGER NOT NULL,
                value   REAL    NOT NULL,
                quality TEXT    NOT NULL,
                PRIMARY KEY (tag_id, ts)
            );
            CREATE INDEX IF NOT EXISTS idx_samples_tag_ts ON samples(tag_id, ts);

            CREATE TABLE IF NOT EXISTS alarm_events (
                id       INTEGER PRIMARY KEY AUTOINCREMENT,
                alarm_id TEXT    NOT NULL,
                tag_id   TEXT    NOT NULL,
                level    TEXT    NOT NULL,
                message  TEXT    NOT NULL,
                value    REAL    NOT NULL,
                state    TEXT    NOT NULL,
                ts       INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_alarm_events_ts ON alarm_events(ts);
            "#,
        )?;
        Ok(())
    }

    /// 批量写入良好质量的点位样本，返回写入条数。
    pub fn append_samples(&self, values: &[TagValue]) -> anyhow::Result<usize> {
        let mut conn = self
            .conn
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let tx = conn.transaction()?;
        let mut n = 0;
        {
            let mut stmt = tx.prepare(
                "INSERT OR REPLACE INTO samples(tag_id, ts, value, quality) VALUES (?1, ?2, ?3, ?4)",
            )?;
            for v in values {
                if v.quality == Quality::Good {
                    stmt.execute(params![v.id, v.ts, v.value, v.quality.as_str()])?;
                    n += 1;
                }
            }
        }
        tx.commit()?;
        Ok(n)
    }

    pub fn append_alarm_event(&self, event: &AlarmEvent) -> anyhow::Result<()> {
        let conn = self
            .conn
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        conn.execute(
            "INSERT INTO alarm_events(alarm_id, tag_id, level, message, value, state, ts)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                event.alarm_id,
                event.tag_id,
                event.level.as_str(),
                event.message,
                event.value,
                event.state,
                event.ts
            ],
        )?;
        Ok(())
    }

    pub fn query_history(
        &self,
        tag_id: &str,
        from: i64,
        to: i64,
        limit: usize,
    ) -> anyhow::Result<Vec<Sample>> {
        let conn = self
            .conn
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut stmt = conn.prepare(
            "SELECT ts, value, quality FROM (
                 SELECT ts, value, quality FROM samples
                 WHERE tag_id = ?1 AND ts BETWEEN ?2 AND ?3
                 ORDER BY ts DESC LIMIT ?4
             ) ORDER BY ts ASC",
        )?;
        let rows = stmt.query_map(params![tag_id, from, to, limit as i64], |row| {
            Ok(Sample {
                ts: row.get(0)?,
                value: row.get(1)?,
                quality: row.get(2)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn query_alarm_events(&self, limit: usize) -> anyhow::Result<Vec<AlarmEventRow>> {
        let conn = self
            .conn
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut stmt = conn.prepare(
            "SELECT id, alarm_id, tag_id, level, message, value, state, ts
             FROM alarm_events ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |row| {
            Ok(AlarmEventRow {
                id: row.get(0)?,
                alarm_id: row.get(1)?,
                tag_id: row.get(2)?,
                level: row.get(3)?,
                message: row.get(4)?,
                value: row.get(5)?,
                state: row.get(6)?,
                ts: row.get(7)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn count_samples(&self) -> anyhow::Result<i64> {
        let conn = self
            .conn
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM samples", [], |r| r.get(0))?;
        Ok(n)
    }

    /// 清理超过保留期的数据。
    pub fn purge_before(&self, ts: i64) -> anyhow::Result<usize> {
        let conn = self
            .conn
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let n = conn.execute("DELETE FROM samples WHERE ts < ?1", params![ts])?;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::AlarmLevel;

    fn tv(id: &str, ts: i64, value: f64, q: Quality) -> TagValue {
        TagValue {
            id: id.into(),
            name: id.into(),
            unit: "U".into(),
            value,
            quality: q,
            ts,
            decimals: 1,
            group: String::new(),
            device_id: "default".into(),
        }
    }

    #[test]
    fn append_and_query_history() {
        let h = Historian::open_in_memory().unwrap();
        let n = h
            .append_samples(&[
                tv("a", 1000, 1.5, Quality::Good),
                tv("a", 2000, 2.5, Quality::Good),
                tv("a", 3000, 3.5, Quality::Bad), // 坏质量不写
                tv("b", 2000, 9.0, Quality::Good),
            ])
            .unwrap();
        assert_eq!(n, 3);
        let s = h.query_history("a", 0, 9999, 100).unwrap();
        assert_eq!(s.len(), 2);
        assert_eq!(s[1].value, 2.5);
        assert_eq!(h.count_samples().unwrap(), 3);
    }

    #[test]
    fn query_history_returns_latest_limit() {
        let h = Historian::open_in_memory().unwrap();
        let values: Vec<TagValue> = (1..=5)
            .map(|i| tv("a", i * 1000, i as f64, Quality::Good))
            .collect();
        h.append_samples(&values).unwrap();
        let s = h.query_history("a", 0, 9999, 2).unwrap();
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].ts, 4000);
        assert_eq!(s[1].ts, 5000);
        assert_eq!(s[1].value, 5.0);
    }

    #[test]
    fn alarm_event_roundtrip() {
        let h = Historian::open_in_memory().unwrap();
        h.append_alarm_event(&AlarmEvent {
            alarm_id: "a1".into(),
            tag_id: "t".into(),
            level: AlarmLevel::Critical,
            message: "温度高".into(),
            value: 90.0,
            state: "ACTIVATED".into(),
            ts: 123,
        })
        .unwrap();
        let rows = h.query_alarm_events(10).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].message, "温度高");
        assert_eq!(rows[0].level, "critical");
    }

    #[test]
    fn purge_old_samples() {
        let h = Historian::open_in_memory().unwrap();
        h.append_samples(&[
            tv("a", 100, 1.0, Quality::Good),
            tv("a", 200, 2.0, Quality::Good),
        ])
        .unwrap();
        assert_eq!(h.purge_before(150).unwrap(), 1);
        assert_eq!(h.count_samples().unwrap(), 1);
    }
}
