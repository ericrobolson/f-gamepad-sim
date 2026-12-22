use crate::engine::{Engine, Job};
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
struct Submission {
    script: String,
    name: Option<String>,
}
type Reply = Result<Json<Value>, (StatusCode, Json<Value>)>;
fn submit(e: Shared, s: Submission, play: bool) -> Reply {
    let runs = parse(&s.script).map_err(|err| {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({"error":err.to_string()})),
        )
    })?;
    if !play {
        return Ok(Json(
            json!({"frames":runs.iter().map(|r|r.ticks).sum::<u64>()}),
        ));
    }
    let mut engine = e.lock().unwrap();
    if engine.queued().count() >= 128 {
        return Err((
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({"error":"queue full"})),
        ));
    }
    Ok(Json(json!(
        engine.enqueue(s.name.unwrap_or_else(|| "inline".into()), runs)
    )))
}
async fn status(State(e): State<Shared>) -> Json<Value> {
    let e = e.lock().unwrap();
    let remaining = e.current().map_or(0, |j| j.frames - j.tick);
    Json(json!({
        "hz": e.hz,
        "current": e.current(),
        "remaining_seconds": remaining as f64 / e.hz as f64,
        "queue_length": e.queued().count(),
        "connected": e.connected,
        "effective": e.effective,
        "overruns": e.overruns
    }))
}

async fn play(State(e): State<Shared>, Json(s): Json<Submission>) -> Reply {
    submit(e, s, true)
}

async fn check(State(e): State<Shared>, Json(s): Json<Submission>) -> Reply {
    submit(e, s, false)
}

async fn queue(State(e): State<Shared>) -> Json<Vec<Job>> {
    Json(e.lock().unwrap().queued().cloned().collect())
}

async fn job(State(e): State<Shared>, Path(id): Path<u64>) -> Result<Json<Job>, StatusCode> {
    e.lock()
        .unwrap()
        .find(id)
        .cloned()
        .map(Json)
        .ok_or(StatusCode::NOT_FOUND)
}

async fn stop(State(e): State<Shared>) -> Json<Value> {
    e.lock().unwrap().stop();
    Json(json!({"stopped": true}))
}

pub fn router(e: Shared) -> Router {
    Router::new()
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
