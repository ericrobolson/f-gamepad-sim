use anyhow::{Result, bail};
use std::{net::SocketAddr, time::Duration};

pub const DEFAULT: SocketAddr =
    SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), 7878);
pub const POLL: Duration = Duration::from_millis(30);
pub const TIMEOUT: Duration = Duration::from_secs(10);
#[derive(serde::Deserialize)]
pub struct Check {
    pub frames: u64,
}
#[derive(serde::Deserialize)]
pub struct Stop {
    pub stopped: bool,
}
pub fn api_url(addr: SocketAddr) -> Result<String> {
    // HTTP is permitted only on loopback by the shared API base policy.
    f_core::http::api_base(&format!("http://{addr}/api"))
        .map(String::from)
        .map_err(|_| anyhow::anyhow!("expected a loopback address"))
}

pub fn decode<T: serde::de::DeserializeOwned>(
    status: reqwest::StatusCode,
    bytes: &[u8],
) -> Result<T> {
    if !status.is_success() {
        bail!("HTTP {status}: {}", String::from_utf8_lossy(bytes))
    }
    Ok(serde_json::from_slice(bytes)?)
}

#[derive(serde::Serialize)]
pub struct Submission<'a> {
    pub name: &'a str,
    pub script: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    window: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<&'a str>,
}
impl<'a> Submission<'a> {
    pub fn new(name: &'a str, script: &'a str) -> Self {
        Self {
            name,
            script,
            window: None,
            title: None,
        }
    }
    #[cfg(feature = "window")]
    pub fn guarded(mut self, window: &'a crate::Window) -> Self {
        self.window = Some(window.id());
        self.title = Some(window.title());
        self
    }
    pub fn path(&self) -> &'static str {
        if self.window.is_some() {
            "play-focused"
        } else {
            "play"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_loopback_api_addresses() {
        assert_eq!(
            api_url("[::1]:7878".parse().unwrap()).unwrap(),
            "http://[::1]:7878/api"
        );
        assert_eq!(api_url(DEFAULT).unwrap(), "http://127.0.0.1:7878/api");
        assert!(api_url("192.0.2.1:7878".parse().unwrap()).is_err());
    }
}
