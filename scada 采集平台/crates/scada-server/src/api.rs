use crate::state::{AppState, DeviceStatus};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;
use tower_http::trace::TraceLayer;

pub fn router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/assets/style.css", get(style_css))
        .route("/assets/app.js", get(app_js))
        .route("/api/health", get(health))
        .route("/api/snapshot", get(snapshot))
        .route("/api/tags", get(tags))
        .route("/api/devices", get(devices))
        .route("/api/alarms", get(alarms))
        .route("/api/alarms/{id}/ack", post(ack_alarm))
        .route("/api/history/{tag_id}", get(history))
        .route("/api/alarm-events", get(alarm_events))
        .route("/ws", get(ws_handler))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

async fn index() -> Html<&'static str> {
    Html(include_str!("../web/index.html"))
}

async fn style_css() -> Response {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        include_str!("../web/style.css"),
    )
        .into_response()
}

async fn app_js() -> Response {
    (
        [(
            header::CONTENT_TYPE,
            "application/javascript; charset=utf-8",
        )],
        include_str!("../web/app.js"),
    )
        .into_response()
}

async fn health(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(serde_json::json!({
        "status": "ok",
        "service": "rust-scada",
        "version": env!("CARGO_PKG_VERSION"),
        "historian": state.historian.backend_name(),
        "scenario": state.config.site.scenario,
    }))
}

#[derive(Serialize)]
struct SiteInfo {
    name: String,
    code: String,
    location: String,
    scenario: String,
}

#[derive(Serialize)]
struct Stats {
    total_tags: usize,
    good_tags: usize,
    active_alarms: usize,
    history_points: i64,
    uptime_sec: i64,
    collector_online: bool,
    historian: &'static str,
}

#[derive(Serialize)]
struct SnapshotPayload {
    #[serde(rename = "type")]
    kind: &'static str,
    ts: i64,
    site: SiteInfo,
    tags: Vec<scada_core::TagValue>,
    alarms: Vec<scada_core::AlarmSnapshot>,
    devices: Vec<DeviceStatus>,
    stats: Stats,
}

fn build_snapshot(state: &AppState) -> SnapshotPayload {
    let tags = state.tags.snapshot();
    let good_tags = tags
        .iter()
        .filter(|t| t.quality == scada_core::Quality::Good)
        .count();
    let alarms = state
        .alarms
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .snapshot();
    let active_alarms = alarms.iter().filter(|a| a.active).count();
    SnapshotPayload {
        kind: "snapshot",
        ts: scada_core::now_ms(),
        site: SiteInfo {
            name: state.config.site.name.clone(),
            code: state.config.site.code.clone(),
            location: state.config.site.location.clone(),
            scenario: state.config.site.scenario.clone(),
        },
        tags,
        alarms,
        devices: state.device_statuses(),
        stats: Stats {
            total_tags: state.tags.count(),
            good_tags,
            active_alarms,
            history_points: state.history_points(),
            uptime_sec: state.uptime_sec(),
            collector_online: state.collector_online(),
            historian: state.historian.backend_name(),
        },
    }
}

async fn snapshot(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(build_snapshot(&state))
}

async fn tags(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(serde_json::json!({ "tags": state.tags.snapshot() }))
}

async fn devices(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    Json(serde_json::json!({ "devices": state.device_statuses() }))
}

async fn alarms(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let snapshot = state
        .alarms
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .snapshot();
    Json(serde_json::json!({ "alarms": snapshot }))
}

async fn perform_ack(state: &AppState, alarm_id: &str) -> bool {
    let event = state
        .alarms
        .lock()
        .unwrap()
        .ack_with_event(alarm_id, scada_core::now_ms());
    if let Some(ev) = event {
        if let Err(e) = state.historian.append_alarm_event(&ev).await {
            tracing::error!(error = %e, alarm = %alarm_id, "确认报警事件写库失败");
        }
        true
    } else {
        false
    }
}

async fn ack_alarm(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let exists = state
        .alarms
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .has_alarm(&id);
    if !exists {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "alarm not found", "id": id })),
        )
            .into_response();
    }
    let changed = perform_ack(&state, &id).await;
    Json(serde_json::json!({ "ok": changed, "id": id })).into_response()
}

#[derive(Deserialize)]
struct HistoryQuery {
    from: Option<i64>,
    to: Option<i64>,
    limit: Option<usize>,
}

async fn history(
    State(state): State<Arc<AppState>>,
    Path(tag_id): Path<String>,
    Query(q): Query<HistoryQuery>,
) -> impl IntoResponse {
    let to = q.to.unwrap_or_else(scada_core::now_ms);
    let from = q.from.unwrap_or(to - 5 * 60 * 1000);
    let limit = q.limit.unwrap_or(2000).min(20000);

    if !state.config.tags.iter().any(|t| t.id == tag_id) {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "tag not found", "tag_id": tag_id })),
        )
            .into_response();
    }
    if from > to {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "from must be <= to" })),
        )
            .into_response();
    }

    match state
        .historian
        .query_history(&tag_id, from, to, limit)
        .await
    {
        Ok(samples) => Json(serde_json::json!({
            "tag_id": tag_id,
            "from": from,
            "to": to,
            "samples": samples
        }))
        .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn alarm_events(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    match state.historian.query_alarm_events(100).await {
        Ok(rows) => Json(serde_json::json!({ "events": rows })).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn ws_handler(ws: WebSocketUpgrade, State(state): State<Arc<AppState>>) -> impl IntoResponse {
    ws.on_upgrade(move |socket| ws_loop(socket, state))
}

async fn ws_loop(mut socket: WebSocket, state: Arc<AppState>) {
    let mut interval = tokio::time::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            _ = interval.tick() => {
                let payload = match serde_json::to_string(&build_snapshot(&state)) {
                    Ok(p) => p,
                    Err(_) => continue,
                };
                if socket.send(Message::Text(payload.into())).await.is_err() {
                    break;
                }
            }
            msg = socket.recv() => {
                match msg {
                    None | Some(Ok(Message::Close(_))) | Some(Err(_)) => break,
                    Some(Ok(Message::Text(text))) => {
                        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                            if v.get("action").and_then(|x| x.as_str()) == Some("ack") {
                                if let Some(id) = v.get("id").and_then(|x| x.as_str()) {
                                    perform_ack(&state, id).await;
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}
