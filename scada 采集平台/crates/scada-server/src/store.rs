use crate::config::{HistorianBackend, HistorianConfig};
use scada_core::{AlarmEvent, AlarmEventRow, Quality, Sample, TagValue};
use tokio_postgres::NoTls;

/// 历史存储抽象：边缘单机用 SQLite，多站点/中心部署用 PostgreSQL + TimescaleDB。
pub enum HistorianStore {
    Sqlite(scada_core::Historian),
    Postgres(PgHistorian),
}

impl HistorianStore {
    pub async fn open(cfg: &HistorianConfig) -> anyhow::Result<Self> {
        match cfg.backend {
            HistorianBackend::Sqlite => Ok(Self::Sqlite(scada_core::Historian::open(&cfg.path)?)),
            HistorianBackend::Postgres => {
                if cfg.url.is_empty() {
                    anyhow::bail!("historian.backend = postgres 时必须配置 historian.url");
                }
                Ok(Self::Postgres(PgHistorian::connect(&cfg.url).await?))
            }
        }
    }

    pub fn backend_name(&self) -> &'static str {
        match self {
            Self::Sqlite(_) => "sqlite",
            Self::Postgres(_) => "postgres",
        }
    }

    pub async fn append_samples(&self, values: &[TagValue]) -> anyhow::Result<usize> {
        match self {
            Self::Sqlite(h) => h.append_samples(values),
            Self::Postgres(h) => h.append_samples(values).await,
        }
    }

    pub async fn append_alarm_event(&self, event: &AlarmEvent) -> anyhow::Result<()> {
        match self {
            Self::Sqlite(h) => h.append_alarm_event(event),
            Self::Postgres(h) => h.append_alarm_event(event).await,
        }
    }

    pub async fn query_history(
        &self,
        tag_id: &str,
        from: i64,
        to: i64,
        limit: usize,
    ) -> anyhow::Result<Vec<Sample>> {
        match self {
            Self::Sqlite(h) => h.query_history(tag_id, from, to, limit),
            Self::Postgres(h) => h.query_history(tag_id, from, to, limit).await,
        }
    }

    pub async fn query_alarm_events(&self, limit: usize) -> anyhow::Result<Vec<AlarmEventRow>> {
        match self {
            Self::Sqlite(h) => h.query_alarm_events(limit),
            Self::Postgres(h) => h.query_alarm_events(limit).await,
        }
    }

    pub async fn count_samples(&self) -> anyhow::Result<i64> {
        match self {
            Self::Sqlite(h) => h.count_samples(),
            Self::Postgres(h) => h.count_samples().await,
        }
    }

    pub async fn purge_before(&self, ts: i64) -> anyhow::Result<usize> {
        match self {
            Self::Sqlite(h) => h.purge_before(ts),
            Self::Postgres(h) => h.purge_before(ts).await,
        }
    }
}

/// PostgreSQL 历史库。建表时会尽力创建 TimescaleDB hypertable；
/// 没有 TimescaleDB 扩展时自动退化为普通 PostgreSQL 表（功能不变）。
pub struct PgHistorian {
    url: String,
    client: tokio::sync::Mutex<tokio_postgres::Client>,
}

impl PgHistorian {
    async fn establish(url: &str) -> anyhow::Result<tokio_postgres::Client> {
        let (client, connection) = tokio_postgres::connect(url, NoTls)
            .await
            .map_err(|e| anyhow::anyhow!("连接 PostgreSQL 失败: {}", e))?;
        tokio::spawn(async move {
            if let Err(e) = connection.await {
                tracing::warn!(error = %e, "PostgreSQL 连接异常");
            }
        });
        Ok(client)
    }

    pub async fn connect(url: &str) -> anyhow::Result<Self> {
        let client = Self::establish(url).await?;

        client
            .batch_execute(
                r#"
                CREATE TABLE IF NOT EXISTS samples (
                    tag_id  TEXT             NOT NULL,
                    ts      BIGINT           NOT NULL,
                    value   DOUBLE PRECISION NOT NULL,
                    quality TEXT             NOT NULL,
                    PRIMARY KEY (tag_id, ts)
                );
                CREATE INDEX IF NOT EXISTS idx_samples_tag_ts ON samples(tag_id, ts);

                CREATE TABLE IF NOT EXISTS alarm_events (
                    id       BIGSERIAL PRIMARY KEY,
                    alarm_id TEXT             NOT NULL,
                    tag_id   TEXT             NOT NULL,
                    level    TEXT             NOT NULL,
                    message  TEXT             NOT NULL,
                    value    DOUBLE PRECISION NOT NULL,
                    state    TEXT             NOT NULL,
                    ts       BIGINT           NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_alarm_events_ts ON alarm_events(ts);
                "#,
            )
            .await?;

        // TimescaleDB 是可选项：没有扩展时保持普通表。
        let hypertable_ok = client
            .batch_execute("CREATE EXTENSION IF NOT EXISTS timescaledb;")
            .await
            .is_ok()
            && client
                .batch_execute(
                    "SELECT create_hypertable('samples', 'ts', chunk_time_interval => 86400000, if_not_exists => TRUE);",
                )
                .await
                .is_ok();

        if hypertable_ok {
            tracing::info!("PostgreSQL + TimescaleDB hypertable 已就绪");
        } else {
            tracing::info!("PostgreSQL 历史库已连接（未启用 TimescaleDB，使用普通表）");
        }
        Ok(Self {
            url: url.to_string(),
            client: tokio::sync::Mutex::new(client),
        })
    }

    async fn lock_client(&self) -> anyhow::Result<tokio::sync::MutexGuard<'_, tokio_postgres::Client>> {
        let mut guard = self.client.lock().await;
        if guard.is_closed() {
            tracing::warn!("PostgreSQL 连接已关闭，尝试重连");
            *guard = Self::establish(&self.url).await?;
        }
        Ok(guard)
    }

    pub async fn append_samples(&self, values: &[TagValue]) -> anyhow::Result<usize> {
        let mut client = self.lock_client().await?;
        let tx = client.transaction().await?;
        let mut n = 0;
        for v in values {
            if v.quality != Quality::Good || !v.value.is_finite() {
                continue;
            }
            let quality = v.quality.as_str();
            tx.execute(
                "INSERT INTO samples(tag_id, ts, value, quality) VALUES ($1, $2, $3, $4)
                 ON CONFLICT (tag_id, ts) DO UPDATE SET value = EXCLUDED.value, quality = EXCLUDED.quality",
                &[&v.id, &v.ts, &v.value, &quality],
            )
            .await?;
            n += 1;
        }
        tx.commit().await?;
        Ok(n)
    }

    pub async fn append_alarm_event(&self, event: &AlarmEvent) -> anyhow::Result<()> {
        let client = self.lock_client().await?;
        client
            .execute(
                "INSERT INTO alarm_events(alarm_id, tag_id, level, message, value, state, ts)
                 VALUES ($1, $2, $3, $4, $5, $6, $7)",
                &[
                    &event.alarm_id,
                    &event.tag_id,
                    &event.level.as_str(),
                    &event.message,
                    &event.value,
                    &event.state,
                    &event.ts,
                ],
            )
            .await?;
        Ok(())
    }

    pub async fn query_history(
        &self,
        tag_id: &str,
        from: i64,
        to: i64,
        limit: usize,
    ) -> anyhow::Result<Vec<Sample>> {
        let client = self.lock_client().await?;
        let rows = client
            .query(
                "SELECT ts, value, quality FROM samples
                 WHERE tag_id = $1 AND ts BETWEEN $2 AND $3
                 ORDER BY ts ASC LIMIT $4",
                &[&tag_id, &from, &to, &(limit as i64)],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| Sample {
                ts: r.get("ts"),
                value: r.get("value"),
                quality: r.get("quality"),
            })
            .collect())
    }

    pub async fn query_alarm_events(&self, limit: usize) -> anyhow::Result<Vec<AlarmEventRow>> {
        let client = self.lock_client().await?;
        let rows = client
            .query(
                "SELECT id, alarm_id, tag_id, level, message, value, state, ts
                 FROM alarm_events ORDER BY id DESC LIMIT $1",
                &[&(limit as i64)],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| AlarmEventRow {
                id: r.get("id"),
                alarm_id: r.get("alarm_id"),
                tag_id: r.get("tag_id"),
                level: r.get("level"),
                message: r.get("message"),
                value: r.get("value"),
                state: r.get("state"),
                ts: r.get("ts"),
            })
            .collect())
    }

    pub async fn count_samples(&self) -> anyhow::Result<i64> {
        let client = self.lock_client().await?;
        let row = client
            .query_one("SELECT COUNT(*) AS n FROM samples", &[])
            .await?;
        Ok(row.get("n"))
    }

    pub async fn purge_before(&self, ts: i64) -> anyhow::Result<usize> {
        let client = self.lock_client().await?;
        let n = client
            .execute("DELETE FROM samples WHERE ts < $1", &[&ts])
            .await?;
        Ok(n as usize)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use scada_core::{AlarmLevel, Quality, TagValue};

    fn tv(id: &str, ts: i64, value: f64) -> TagValue {
        TagValue {
            id: id.into(),
            name: id.into(),
            unit: "U".into(),
            value,
            quality: Quality::Good,
            ts,
            decimals: 1,
            group: String::new(),
            device_id: "default".into(),
        }
    }

    /// 集成测试：需要本地 PostgreSQL。
    /// 运行：TEST_DATABASE_URL=postgres://hedeyou@127.0.0.1:5432/scada_test \
    ///       cargo test -p scada-server pg_historian_roundtrip -- --nocapture
    #[tokio::test]
    async fn pg_historian_roundtrip() {
        let url = match std::env::var("TEST_DATABASE_URL") {
            Ok(v) => v,
            Err(_) => {
                eprintln!("跳过：未设置 TEST_DATABASE_URL");
                return;
            }
        };
        let h = PgHistorian::connect(&url).await.unwrap();
        {
            let client = h.client.lock().await;
            client
                .batch_execute(
                    "DELETE FROM samples WHERE tag_id = 'pg_test_tag';
                     DELETE FROM alarm_events WHERE alarm_id = 'pg_test_alarm';",
                )
                .await
                .unwrap();
        }

        let n = h
            .append_samples(&[
                tv("pg_test_tag", 1000, 1.5),
                tv("pg_test_tag", 2000, 2.5),
                tv("pg_test_tag", 3000, 3.5),
            ])
            .await
            .unwrap();
        assert_eq!(n, 3);
        assert_eq!(h.count_samples().await.unwrap(), 3);

        let history = h.query_history("pg_test_tag", 0, 9999, 100).await.unwrap();
        assert_eq!(history.len(), 3);
        assert_eq!(history[1].value, 2.5);

        h.append_alarm_event(&AlarmEvent {
            alarm_id: "pg_test_alarm".into(),
            tag_id: "pg_test_tag".into(),
            level: AlarmLevel::Critical,
            message: "测试报警".into(),
            value: 99.0,
            state: "ACTIVATED".into(),
            ts: 1500,
        })
        .await
        .unwrap();
        let events = h.query_alarm_events(10).await.unwrap();
        assert!(events.iter().any(|e| e.alarm_id == "pg_test_alarm"));

        assert_eq!(h.purge_before(1500).await.unwrap(), 1);
        assert_eq!(h.count_samples().await.unwrap(), 2);

        let client = h.client.lock().await;
        client
            .batch_execute(
                "DELETE FROM samples WHERE tag_id = 'pg_test_tag';
                 DELETE FROM alarm_events WHERE alarm_id = 'pg_test_alarm';",
            )
            .await
            .unwrap();
    }
}