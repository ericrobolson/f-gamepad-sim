use crate::{Job, Status, transport::*};
use anyhow::{Context, Result};
use reqwest::{Client as Http, RequestBuilder};
use serde_json::json;
use std::net::SocketAddr;

#[derive(Clone, Debug)]
pub struct Client {
    http: Http,
    base: String,
}
#[derive(Debug)]
pub struct JobHandle {
    client: Client,
    pub receipt: Job,
}
impl JobHandle {
    pub async fn wait(&self) -> Result<Job> {
        loop {
            let job = self.client.job(self.receipt.id).await?;
            if job.finished()? {
                return Ok(job);
            }
            tokio::time::sleep(POLL).await;
        }
    }
}
impl Default for Client {
    fn default() -> Self {
        Self::new()
    }
}
impl Client {
    pub fn new() -> Self {
        Self::at(DEFAULT).expect("initialize local HTTP client")
    }
    pub fn at(addr: SocketAddr) -> Result<Self> {
        anyhow::ensure!(addr.ip().is_loopback(), "expected a loopback address");
        let http = Http::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(TIMEOUT)
            .build()?;
        Ok(Self {
            http,
            base: format!("http://{addr}/api"),
        })
    }
    async fn send<T: serde::de::DeserializeOwned>(&self, req: RequestBuilder) -> Result<T> {
        let res = req
            .send()
            .await
            .context("request failed, is f-gamepad-sim serve running?")?;
        decode(res.status(), &res.bytes().await?)
    }
    pub async fn play(&self, script: impl AsRef<str>) -> Result<JobHandle> {
        self.play_named("inline", script).await
    }
    pub async fn play_named(&self, name: &str, script: impl AsRef<str>) -> Result<JobHandle> {
        self.submit(Submission::new(name, script.as_ref())).await
    }
    #[cfg(feature = "window")]
    pub async fn play_guarded(
        &self,
        window: &crate::Window,
        script: impl AsRef<str>,
    ) -> Result<JobHandle> {
        self.play_named_guarded("inline", window, script).await
    }
    #[cfg(feature = "window")]
    pub async fn play_named_guarded(
        &self,
        name: &str,
        window: &crate::Window,
        script: impl AsRef<str>,
    ) -> Result<JobHandle> {
        self.submit(Submission::new(name, script.as_ref()).guarded(window))
            .await
    }
    async fn submit(&self, body: Submission<'_>) -> Result<JobHandle> {
        let path = body.path();
        let receipt = self
            .send(self.http.post(format!("{}/{path}", self.base)).json(&body))
            .await?;
        Ok(JobHandle {
            client: self.clone(),
            receipt,
        })
    }
    pub async fn check(&self, script: impl AsRef<str>) -> Result<u64> {
        Ok(self
            .send::<Check>(
                self.http
                    .post(format!("{}/check", self.base))
                    .json(&json!({"script":script.as_ref()})),
            )
            .await?
            .frames)
    }
    pub async fn status(&self) -> Result<Status> {
        self.send(self.http.get(format!("{}/status", self.base)))
            .await
    }
    pub async fn queue(&self) -> Result<Vec<Job>> {
        self.send(self.http.get(format!("{}/queue", self.base)))
            .await
    }
    pub async fn job(&self, id: u64) -> Result<Job> {
        self.send(self.http.get(format!("{}/jobs/{id}", self.base)))
            .await
    }
    pub async fn stop(&self) -> Result<()> {
        let result: Stop = self
            .send(self.http.post(format!("{}/stop", self.base)))
            .await?;
        anyhow::ensure!(result.stopped, "stop rejected");
        Ok(())
    }
}
