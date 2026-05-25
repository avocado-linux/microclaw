//! HTTP routes for the background scheduler.
//!
//! Today the scheduler is only reachable through agent-callable
//! tools (`schedule_task`, `list_scheduled_tasks`, etc. in
//! `src/tools/schedule.rs`). External UIs that want to surface the
//! scheduled-task list or let the user cancel one would otherwise
//! have to round-trip a chat through the LLM. These routes expose
//! the same DB-level operations as a thin, auth-scoped HTTP surface.
//!
//! All routes accept the same `Authorization: Bearer <api-key>`
//! header the rest of `/api/*` does:
//! - `GET    /api/scheduler/tasks`            — list (filters via query)
//! - `GET    /api/scheduler/tasks/:id`        — single task
//! - `POST   /api/scheduler/tasks/:id/cancel` — set status = cancelled
//! - `POST   /api/scheduler/tasks/:id/pause`  — set status = paused
//! - `POST   /api/scheduler/tasks/:id/resume` — set status = active
//! - `DELETE /api/scheduler/tasks/:id`        — permanent delete
//!
//! Future: history (`get_task_history`) once the agent tool's
//! per-task run log is persisted alongside.

use super::*;
use microclaw_storage::db::ScheduledTask;

#[derive(Debug, serde::Deserialize)]
pub(super) struct ListQuery {
    /// Comma-separated whitelist: `active`, `paused`, `completed`,
    /// `cancelled`, `running`. Empty / missing = include all.
    #[serde(default)]
    pub status: Option<String>,
    /// Narrow to a single chat by numeric id.
    #[serde(default)]
    pub chat_id: Option<i64>,
}

#[derive(Debug, serde::Serialize)]
struct TaskView {
    id: i64,
    chat_id: i64,
    prompt: String,
    schedule_type: String,
    schedule_value: String,
    timezone: String,
    next_run: String,
    last_run: Option<String>,
    status: String,
    created_at: String,
}

impl From<ScheduledTask> for TaskView {
    fn from(t: ScheduledTask) -> Self {
        Self {
            id: t.id,
            chat_id: t.chat_id,
            prompt: t.prompt,
            schedule_type: t.schedule_type,
            schedule_value: t.schedule_value,
            timezone: t.timezone,
            next_run: t.next_run,
            last_run: t.last_run,
            status: t.status,
            created_at: t.created_at,
        }
    }
}

pub(super) async fn api_list_tasks(
    headers: HeaderMap,
    State(state): State<WebState>,
    Query(query): Query<ListQuery>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    metrics_http_inc(&state).await;
    require_scope(&state, &headers, AuthScope::Read).await?;

    let statuses: Vec<String> = query
        .status
        .as_deref()
        .map(|s| {
            s.split(',')
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let chat_id = query.chat_id;

    let tasks = call_blocking(state.app_state.db.clone(), move |db| {
        let refs: Vec<&str> = statuses.iter().map(String::as_str).collect();
        let filter = if refs.is_empty() { None } else { Some(refs.as_slice()) };
        db.list_scheduled_tasks(filter, chat_id)
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let views: Vec<TaskView> = tasks.into_iter().map(TaskView::from).collect();
    Ok(Json(json!({ "ok": true, "tasks": views })))
}

pub(super) async fn api_get_task(
    headers: HeaderMap,
    State(state): State<WebState>,
    Path(id): Path<i64>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    metrics_http_inc(&state).await;
    require_scope(&state, &headers, AuthScope::Read).await?;

    let task = call_blocking(state.app_state.db.clone(), move |db| db.get_task_by_id(id))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    match task {
        Some(t) => Ok(Json(json!({ "ok": true, "task": TaskView::from(t) }))),
        None => Err((StatusCode::NOT_FOUND, "scheduled task not found".into())),
    }
}

pub(super) async fn api_cancel_task(
    headers: HeaderMap,
    State(state): State<WebState>,
    Path(id): Path<i64>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    update_status(state, headers, id, "cancelled").await
}

pub(super) async fn api_pause_task(
    headers: HeaderMap,
    State(state): State<WebState>,
    Path(id): Path<i64>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    update_status(state, headers, id, "paused").await
}

pub(super) async fn api_resume_task(
    headers: HeaderMap,
    State(state): State<WebState>,
    Path(id): Path<i64>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    update_status(state, headers, id, "active").await
}

pub(super) async fn api_delete_task(
    headers: HeaderMap,
    State(state): State<WebState>,
    Path(id): Path<i64>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    metrics_http_inc(&state).await;
    require_scope(&state, &headers, AuthScope::Write).await?;
    let removed = call_blocking(state.app_state.db.clone(), move |db| db.delete_task(id))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(json!({ "ok": true, "deleted": removed })))
}

async fn update_status(
    state: WebState,
    headers: HeaderMap,
    id: i64,
    status: &'static str,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    metrics_http_inc(&state).await;
    require_scope(&state, &headers, AuthScope::Write).await?;
    let updated = call_blocking(state.app_state.db.clone(), move |db| {
        db.update_task_status(id, status)
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    if !updated {
        return Err((StatusCode::NOT_FOUND, "scheduled task not found".into()));
    }
    Ok(Json(json!({ "ok": true, "id": id, "status": status })))
}
