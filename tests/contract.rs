use f_gamepad_sim::{api, engine::Engine};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

#[tokio::test]
async fn job_receipts_queue_limit_and_cancellation() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/api", listener.local_addr().unwrap());
    let app = api::router(Arc::new(Mutex::new(Engine::new(60))));
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let play = |script: &str| {
        client
            .post(format!("{url}/play"))
            .json(&json!({"script":script}))
            .send()
    };

    let invalid = play("1,A\n2,C").await.unwrap();
    assert_eq!(invalid.status(), 400);
    assert_eq!(
        invalid.json::<Value>().await.unwrap(),
        json!({"error":"line 2: invalid input 'C'"})
    );
    for id in 1..=128 {
        let receipt = play("1,A\n2,A").await.unwrap();
        assert_eq!(receipt.status(), 200);
        assert_eq!(
            receipt.json::<Value>().await.unwrap(),
            json!({
                "name":"inline", "id":id, "status":"queued", "frames":3, "tick":0, "hz":60
            })
        );
    }
    let full = play("1").await.unwrap();
    assert_eq!(full.status(), 429);
    assert_eq!(
        full.json::<Value>().await.unwrap(),
        json!({"error":"queue full"})
    );
    let response = client.post(format!("{url}/stop")).send().await.unwrap();
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({"stopped":true})
    );
    assert_eq!(play("1").await.unwrap().status(), 200);
    server.abort();
}
