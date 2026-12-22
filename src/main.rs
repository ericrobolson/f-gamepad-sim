use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use f_gamepad_sim::{
    api,
    engine::{Clock, Engine, Timer},
    linux::{Physical, Virtual},
    script::parse,
};
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Parser)]
#[command(version, about = "Play Xbox, keyboard and mouse scripts on Linux")]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}
#[derive(Subcommand)]
enum Cmd {
    /// Start the virtual controller, keyboard, mouse and localhost API.
    Serve {
        #[arg(long,default_value_t=60,value_parser=clap::value_parser!(u32).range(1..=1000))]
        hz: u32,
        #[arg(long)]
        no_merge: bool,
    },
    /// Queue a TAS file (use - for stdin).
    Run {
        file: String,
        #[arg(long)]
        wait: bool,
    },
    /// Queue inline TAS text.
    Play {
        script: String,
        #[arg(long)]
        wait: bool,
    },
    /// Validate a file offline.
    Check {
        file: String,
    },
    /// Print each tick as JSON offline, starting at zero.
    Preview {
        file: String,
    },
    Status,
    Queue,
    Stop,
}
fn read(file: &str) -> Result<String> {
    if file == "-" {
        let mut text = String::new();
        std::io::stdin().read_to_string(&mut text)?;
        Ok(text)
    } else {
        Ok(fs::read_to_string(file).with_context(|| format!("reading {file}"))?)
    }
}
struct Real(Instant);
impl Clock for Real {
    fn now(&self) -> Duration {
        self.0.elapsed()
    }
    fn sleep(&mut self, d: Duration) {
        std::thread::sleep(d)
    }
}
const ADDR: &str = "127.0.0.1:7878";
async fn serve(hz: u32, merge: bool) -> Result<()> {
    let listener = tokio::net::TcpListener::bind(ADDR).await?;
    let mut output = Virtual::open()?;
    let mut input = Physical::new(merge);
    let engine = Arc::new(Mutex::new(Engine::new(hz)));
    engine.lock().unwrap().tick(&mut input, &mut output)?;
    let app = api::router(engine.clone());
    let quit = Arc::new(AtomicBool::new(false));
    let stop = quit.clone();
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let worker =
        std::thread::Builder::new()
            .name("gamepad".into())
            .spawn(move || -> Result<()> {
                let _tx = tx;
                let mut timer = Timer::default();
                let mut clock = Real(Instant::now());
                while !stop.load(Ordering::Relaxed) {
                    engine.lock().unwrap().tick(&mut input, &mut output)?;
                    if timer.wait(&mut clock, hz) {
                        engine.lock().unwrap().overruns += 1;
                    }
                }
                Ok(())
            })?;
    tracing::info!("listening on http://{ADDR} at {hz} Hz");
    let result = tokio::select! {
        result = async { axum::serve(listener, app).await } => result,
        result = tokio::signal::ctrl_c() => result,
        _ = term.recv() => Ok(()),
        _ = rx => Ok(()),
    };
    quit.store(true, Ordering::Relaxed);
    worker
        .join()
        .map_err(|_| anyhow::anyhow!("playback thread panicked"))??;
    Ok(result?)
}
struct Client {
    http: reqwest::Client,
}
fn job_finished(reply: &Value) -> Result<bool> {
    match reply["status"].as_str() {
        Some("queued" | "running") => Ok(false),
        Some("completed") => Ok(true),
        Some("cancelled") => bail!("job cancelled"),
        _ => bail!("invalid job status: {}", reply["status"]),
    }
}

impl Client {
    async fn call(&self, path: &str, body: Option<Value>) -> Result<Value> {
        let url = format!("http://{ADDR}/api/{path}");
        let req = match body {
            Some(b) => self.http.post(url).json(&b),
            None => self.http.get(url),
        };
        let res = req
            .send()
            .await
            .context("request failed, is f-gamepad-sim serve running?")?;
        if !res.status().is_success() {
            bail!("{}: {}", res.status(), res.text().await?)
        }
        Ok(res.json().await?)
    }
    async fn play(&self, script: String, name: String, wait: bool) -> Result<()> {
        let job = self
            .call("play", Some(json!({"name":name,"script":script})))
            .await?;
        println!("{job}");
        if wait {
            let id = job["id"].as_u64().context("missing or invalid job ID")?;
            let path = format!("jobs/{id}");
            loop {
                tokio::time::sleep(Duration::from_millis(30)).await;
                let j = self.call(&path, None).await?;
                if job_finished(&j)? {
                    break;
                }
            }
        }
        Ok(())
    }
}
#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    tracing_subscriber::fmt().init();
    let cmd = Cli::parse().command;
    match &cmd {
        Cmd::Serve { hz, no_merge } => return serve(*hz, !no_merge).await,
        Cmd::Check { file } | Cmd::Preview { file } => {
            let runs = parse(&read(file)?)?;
            if matches!(cmd, Cmd::Check { .. }) {
                println!("{} ticks", runs.iter().map(|r| r.ticks).sum::<u64>());
            } else {
                let mut out = std::io::stdout().lock();
                let mut tick = 0u64;
                for r in runs {
                    for _ in 0..r.ticks {
                        writeln!(out, "{}", json!({"tick":tick,"state":r.state}))?;
                        tick += 1;
                    }
                }
            }
            return Ok(());
        }
        _ => {}
    }
    let client = Client {
        http: reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()?,
    };
    let data = match cmd {
        Cmd::Run { file, wait } => return client.play(read(&file)?, file, wait).await,
        Cmd::Play { script, wait } => return client.play(script, "inline".into(), wait).await,
        Cmd::Status => client.call("status", None).await?,
        Cmd::Queue => client.call("queue", None).await?,
        Cmd::Stop => client.call("stop", Some(json!({}))).await?,
        _ => unreachable!(),
    };
    println!("{}", serde_json::to_string_pretty(&data)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wait_only_polls_live_jobs() {
        for status in ["queued", "running"] {
            assert!(!job_finished(&json!({"status":status})).unwrap());
        }
        assert!(job_finished(&json!({"status":"completed"})).unwrap());
        for invalid in [
            json!({}),
            json!({"status":"other"}),
            json!({"status":"cancelled"}),
        ] {
            assert!(job_finished(&invalid).is_err());
        }
    }
}
