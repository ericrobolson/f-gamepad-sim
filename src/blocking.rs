use crate::{Job, Status, transport::*};
use anyhow::{Context, Result};
use reqwest::blocking::{Client as Http, RequestBuilder};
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
    pub fn wait(&self) -> Result<Job> {
        loop {
            let job = self.client.job(self.receipt.id)?;
            if job.finished()? {
                return Ok(job);
            }
            std::thread::sleep(POLL);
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
    fn send<T: serde::de::DeserializeOwned>(&self, req: RequestBuilder) -> Result<T> {
        let res = req
            .send()
            .context("request failed, is f-gamepad-sim serve running?")?;
        decode(res.status(), &res.bytes()?)
    }
    pub fn play(&self, script: impl AsRef<str>) -> Result<JobHandle> {
        self.play_named("inline", script)
    }
    pub fn play_named(&self, name: &str, script: impl AsRef<str>) -> Result<JobHandle> {
        self.submit(Submission::new(name, script.as_ref()))
    }
    #[cfg(feature = "window")]
    pub fn play_guarded(
        &self,
        window: &crate::Window,
        script: impl AsRef<str>,
    ) -> Result<JobHandle> {
        self.play_named_guarded("inline", window, script)
    }
    #[cfg(feature = "window")]
    pub fn play_named_guarded(
        &self,
        name: &str,
        window: &crate::Window,
        script: impl AsRef<str>,
    ) -> Result<JobHandle> {
        self.submit(Submission::new(name, script.as_ref()).guarded(window))
    }
    fn submit(&self, body: Submission<'_>) -> Result<JobHandle> {
        let path = body.path();
        let receipt = self.send(self.http.post(format!("{}/{path}", self.base)).json(&body))?;
        Ok(JobHandle {
            client: self.clone(),
            receipt,
        })
    }
    pub fn check(&self, script: impl AsRef<str>) -> Result<u64> {
        Ok(self
            .send::<Check>(
                self.http
                    .post(format!("{}/check", self.base))
                    .json(&json!({"script":script.as_ref()})),
            )?
            .frames)
    }
    pub fn status(&self) -> Result<Status> {
        self.send(self.http.get(format!("{}/status", self.base)))
    }
    pub fn queue(&self) -> Result<Vec<Job>> {
        self.send(self.http.get(format!("{}/queue", self.base)))
    }
    pub fn job(&self, id: u64) -> Result<Job> {
        self.send(self.http.get(format!("{}/jobs/{id}", self.base)))
    }
    pub fn stop(&self) -> Result<()> {
        let result: Stop = self.send(self.http.post(format!("{}/stop", self.base)))?;
        anyhow::ensure!(result.stopped, "stop rejected");
        Ok(())
    }
}
