use crate::config::{HistorianBackend, HistorianConfig};
use deadpool_postgres::{Config as PgPoolConfig, Pool, Runtime};
use scada_core::{AlarmEvent, AlarmEventRow, Quality, Sample, TagValue};
use std::sync::Arc;
use tokio_postgres::NoTls;

/// 历史存储抽象：边缘单机用 SQLite，多站点/中心部署用 PostgreSQL + TimescaleDB。
pub enum HistorianStore {
    Sqlite(Arc<scada_core::Historian>),
    Postgres(PgHistorian),
}

impl HistorianStore {
    pub async fn open(cfg: &HistorianConfig) -> anyhow::Result<Self> {
        match cfg.backend {
            HistorianBackend::Sqlite => Ok(Self::Sqlite(Arc::new(scada_core::Historian::open(
                &cfg.path,
            )?))),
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
            Self::Sqlite(h) => {
                let h = h.clone();
                let values = values.to_vec();
                blocking(move || h.append_samples(&values)).await
            }
            Self::Postgres(h) => h.append_samples(values).await,
        }
    }

    pub async fn append_alarm_event(&self, event: &AlarmEvent) -> anyhow::Result<()> {
        match self {
            Self::Sqlite(h) => {
                let h = h.clone();
                let event = event.clone();
                blocking(move || h.append_alarm_event(&event)).await
            }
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
            Self::Sqlite(h) => {
                let h = h.clone();
                let tag_id = tag_id.to_string();
                blocking(move || h.query_history(&tag_id, from, to, limit)).await
            }
            Self::Postgres(h) => h.query_history(tag_id, from, to, limit).await,
        }
    }

    pub async fn query_alarm_events(&self, limit: usize) -> anyhow::Result<Vec<AlarmEventRow>> {
        match self {
            Self::Sqlite(h) => {
                let h = h.clone();
                blocking(move || h.query_alarm_events(limit)).await
            }
            Self::Postgres(h) => h.query_alarm_events(limit).await,
        }
    }

    pub async fn count_samples(&self) -> anyhow::Result<i64> {
        match self {
            Self::Sqlite(h) => {
                let h = h.clone();
                blocking(move || h.count_samples()).await
            }
            Self::Postgres(h) => h.count_samples().await,
        }
    }

    pub async fn purge_before(&self, ts: i64) -> anyhow::Result<usize> {
        match self {
            Self::Sqlite(h) => {
                let h = h.clone();
                blocking(move || h.purge_before(ts)).await
            }
            Self::Postgres(h) => h.purge_before(ts).await,
        }
    }
}

/// SQLite 是同步库，必须离开 Tokio worker 线程执行，避免 WAL checkpoint / 大批量 DELETE
/// 阻塞采集和 WebSocket 调度。
async fn blocking<T, F>(f: F) -> anyhow::Result<T>
where
    T: Send + 'static,
    F: FnOnce() -> anyhow::Result<T> + Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| anyhow::anyhow!("SQLite blocking task 失败: {}", e))?
}

/// PostgreSQL 历史库使用连接池 + `UNNEST` 批量 upsert，
/// 避免单连接 Mutex 串行化以及 N 个点位 N 次网络往返。
pub struct PgHistorian {
    pool: Pool,
}

impl PgHistorian {
    pub async fn connect(url: &str) -> anyhow::Result<Self> {
        let mut cfg = PgPoolConfig::new();
        cfg.url = Some(url.to_string());
        let pool = cfg
            .create_pool(Some(Runtime::Tokio1), NoTls)
            .map_err(|e| anyhow::anyhow!("创建 PostgreSQL 连接池失败: {}", e))?;

        let client = pool
            .get()
            .await
            .map_err(|e| anyhow::anyhow!("获取 PostgreSQL 连接失败: {}", e))?;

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
        Ok(Self { pool })
    }

    pub async fn append_samples(&self, values: &[TagValue]) -> anyhow::Result<usize> {
        let client = self.pool.get().await?;
        let valid: Vec<&TagValue> = values
            .iter()
            .filter(|v| v.quality == Quality::Good && v.value.is_finite())
            .collect();
        if valid.is_empty() {
            return Ok(0);
        }
        let tag_ids: Vec<&str> = valid.iter().map(|v| v.id.as_str()).collect();
        let timestamps: Vec<i64> = valid.iter().map(|v| v.ts).collect();
        let vals: Vec<f64> = valid.iter().map(|v| v.value).collect();
        let qualities: Vec<&str> = valid.iter().map(|v| v.quality.as_str()).collect();

        client
            .execute(
                "INSERT INTO samples(tag_id, ts, value, quality)
                 SELECT * FROM UNNEST($1::text[], $2::bigint[], $3::double precision[], $4::text[])
                 ON CONFLICT (tag_id, ts) DO UPDATE
                 SET value = EXCLUDED.value, quality = EXCLUDED.quality",
                &[&tag_ids, &timestamps, &vals, &qualities],
            )
            .await?;
        Ok(valid.len())
    }

    pub async fn append_alarm_event(&self, event: &AlarmEvent) -> anyhow::Result<()> {
        let client = self.pool.get().await?;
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
        let client = self.pool.get().await?;
        let rows = client
            .query(
                "SELECT ts, value, quality FROM (
                     SELECT ts, value, quality FROM samples
                     WHERE tag_id = $1 AND ts BETWEEN $2 AND $3
                     ORDER BY ts DESC LIMIT $4
                 ) latest ORDER BY ts ASC",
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
        let client = self.pool.get().await?;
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
        let client = self.pool.get().await?;
        let row = client
            .query_one("SELECT COUNT(*) AS n FROM samples", &[])
            .await?;
        Ok(row.get("n"))
    }

    pub async fn purge_before(&self, ts: i64) -> anyhow::Result<usize> {
        let client = self.pool.get().await?;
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

    async fn count_for_tag(h: &PgHistorian, tag_id: &str) -> i64 {
        let client = h.pool.get().await.unwrap();
        client
            .query_one(
                "SELECT COUNT(*) AS n FROM samples WHERE tag_id = $1",
                &[&tag_id],
            )
            .await
            .unwrap()
            .get("n")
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
            let client = h.pool.get().await.unwrap();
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
        assert_eq!(count_for_tag(&h, "pg_test_tag").await, 3);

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

        let client = h.pool.get().await.unwrap();
        let purged = client
            .execute(
                "DELETE FROM samples WHERE tag_id = 'pg_test_tag' AND ts < $1",
                &[&1500i64],
            )
            .await
            .unwrap();
        assert_eq!(purged, 1);
        assert_eq!(count_for_tag(&h, "pg_test_tag").await, 2);

        let client = h.pool.get().await.unwrap();
        client
            .batch_execute(
                "DELETE FROM samples WHERE tag_id = 'pg_test_tag';
                 DELETE FROM alarm_events WHERE alarm_id = 'pg_test_alarm';",
            )
            .await
            .unwrap();
    }
}
