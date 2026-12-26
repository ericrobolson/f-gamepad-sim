use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use f_gamepad_sim::{Client, Simulator, script::parse};
use serde_json::json;
use std::{
    fs,
    io::{Read, Write},
    time::Duration,
};
#[derive(Parser)]
#[command(version, about = "Play Xbox, keyboard and mouse scripts on Linux")]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
    /// Focus this exact X11 title and cancel playback on focus loss.
    #[cfg(feature = "window")]
    #[arg(long, global = true)]
    window: Option<String>,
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
async fn serve(hz: u32, merge: bool) -> Result<()> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:7878").await?;
    let sim = Simulator::builder().hz(hz).merge(merge).start()?;
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    tracing::info!("listening on http://{} at {hz} Hz", listener.local_addr()?);
    let result = tokio::select! {
        result = axum::serve(listener,sim.router()) => result,
        result = tokio::signal::ctrl_c() => result,
        _ = term.recv() => Ok(()),
        _ = async {
            while !sim.is_finished() {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        } => Ok(())
    };
    sim.shutdown()?;
    Ok(result?)
}
#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    tracing_subscriber::fmt().init();
    let cli = Cli::parse();
    let cmd = cli.command;
    #[cfg(feature = "window")]
    anyhow::ensure!(
        cli.window.is_none() || matches!(cmd, Cmd::Play { .. } | Cmd::Run { .. }),
        "--window requires play or run"
    );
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
    let client = Client::new();
    let (script, name, wait) = match cmd {
        Cmd::Run { file, wait } => (read(&file)?, file, wait),
        Cmd::Play { script, wait } => (script, "inline".into(), wait),
        Cmd::Status => return print_json(client.status().await?),
        Cmd::Queue => return print_json(client.queue().await?),
        Cmd::Stop => {
            client.stop().await?;
            return print_json(json!({"stopped":true}));
        }
        _ => unreachable!(),
    };
    #[cfg(feature = "window")]
    let handle = if let Some(title) = cli.window {
        parse(&script)?;
        let window = f_gamepad_sim::Window::find(&title)?;
        window.focus()?;
        window.wait_for_focus()?;
        client.play_named_guarded(&name, &window, script).await?
    } else {
        client.play_named(&name, script).await?
    };
    #[cfg(not(feature = "window"))]
    let handle = client.play_named(&name, script).await?;
    println!("{}", json!(handle.receipt));
    if wait {
        handle.wait().await?;
    }
    Ok(())
}
fn print_json(value: impl serde::Serialize) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(&value)?);
    Ok(())
}
