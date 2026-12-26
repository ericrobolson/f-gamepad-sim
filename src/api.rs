use crate::engine::{Engine, Job, Rejected, Target};
use std::sync::{Arc, Mutex};
pub type Shared = Arc<Mutex<Engine>>;

use crate::script::parse;
use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, post},
};
use serde_json::{Value, json};
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Submission {
    script: String,
    name: Option<String>,
}
type Failure = (StatusCode, Json<Value>);
fn bad(err: anyhow::Error) -> Failure {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({"error":err.to_string()})),
    )
}
fn submit(
    e: Shared,
    name: Option<String>,
    runs: Vec<crate::script::Run>,
    target: Target,
) -> Result<Json<Job>, Failure> {
    let mut engine = e.lock().map_err(|_| {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"error":"worker failed"})),
        )
    })?;
    engine
        .submit(name.unwrap_or_else(|| "inline".into()), runs, target)
        .map(Json)
        .map_err(|err| {
            let code = match err {
                Rejected::Full => StatusCode::TOO_MANY_REQUESTS,
                Rejected::Closed => StatusCode::SERVICE_UNAVAILABLE,
            };
            (code, Json(json!({"error":err.to_string()})))
        })
}
fn lock(e: &Shared) -> Result<std::sync::MutexGuard<'_, Engine>, StatusCode> {
    e.lock().map_err(|_| StatusCode::SERVICE_UNAVAILABLE)
}
async fn status(State(e): State<Shared>) -> Result<Json<crate::Status>, StatusCode> {
    Ok(Json(lock(&e)?.status()))
}

#[cfg(feature = "window")]
#[derive(serde::Deserialize)]
struct Focused {
    title: String,
    window: u32,
    script: String,
    name: Option<String>,
}
#[cfg(feature = "window")]
async fn focused(State(e): State<Shared>, Json(s): Json<Focused>) -> Result<Json<Job>, Failure> {
    let runs = parse(&s.script).map_err(bad)?;
    let window = tokio::task::spawn_blocking(move || crate::Window::find(&s.title))
        .await
        .map_err(|err| bad(err.into()))?
        .map_err(bad)?;
    if window.id() != s.window {
        return Err(bad(anyhow::anyhow!("window changed")));
    }
    submit(e, s.name, runs, Target::Focused(window))
}
async fn play(State(e): State<Shared>, Json(s): Json<Submission>) -> Result<Json<Job>, Failure> {
    submit(e, s.name, parse(&s.script).map_err(bad)?, Target::Any)
}
async fn check(Json(s): Json<Submission>) -> Result<Json<Value>, Failure> {
    let runs = parse(&s.script).map_err(bad)?;
    Ok(Json(
        json!({"frames":runs.iter().map(|r|r.ticks).sum::<u64>()}),
    ))
}

async fn queue(State(e): State<Shared>) -> Result<Json<Vec<Job>>, StatusCode> {
    Ok(Json(lock(&e)?.queued().cloned().collect()))
}

async fn job(State(e): State<Shared>, Path(id): Path<u64>) -> Result<Json<Job>, StatusCode> {
    lock(&e)?
        .find(id)
        .cloned()
        .map(Json)
        .ok_or(StatusCode::NOT_FOUND)
}

async fn stop(State(e): State<Shared>) -> Result<Json<Value>, StatusCode> {
    lock(&e)?.stop();
    Ok(Json(json!({"stopped": true})))
}

pub fn router(e: Shared) -> Router {
    let router = Router::new();
    #[cfg(feature = "window")]
    let router = router.route("/api/play-focused", post(focused));
    router
        .route("/api/status", get(status))
        .route("/api/play", post(play))
        .route("/api/check", post(check))
        .route("/api/queue", get(queue))
        .route("/api/jobs/{id}", get(job))
        .route("/api/stop", post(stop))
        .with_state(e)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    #[tokio::test]
    async fn api() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/api", listener.local_addr().unwrap());
        let engine = Arc::new(Mutex::new(Engine::new(90)));
        let app = router(engine.clone());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let c = reqwest::Client::builder().no_proxy().build().unwrap();
        assert_eq!(
            c.get(format!("{url}/status"))
                .send()
                .await
                .unwrap()
                .status(),
            200
        );
        let post = |path: &str, s: &str| {
            c.post(format!("{url}/{path}"))
                .json(&json!({"script":s}))
                .send()
        };
        let get = |path: &str| c.get(format!("{url}/{path}")).send();
        assert_eq!(post("play", "1,C").await.unwrap().status(), 400);
        assert_eq!(post("check", "1,A").await.unwrap().status(), 200);
        assert_eq!(engine.lock().unwrap().queued().count(), 0);
        let mixed = "2,A,key_w,btn_left,MOVE(1,0)\n1";
        let j = post("play", mixed)
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(j["frames"], 3);
        assert_eq!(j["hz"], 90);
        assert_eq!(
            get("queue").await.unwrap().json::<Value>().await.unwrap()[0]["id"],
            1
        );
        assert_eq!(post("stop", "").await.unwrap().status(), 200);
        assert_eq!(
            get("jobs/1").await.unwrap().json::<Value>().await.unwrap()["status"],
            "cancelled"
        );
        assert_eq!(get("jobs/2").await.unwrap().status(), 404);
    }
}
