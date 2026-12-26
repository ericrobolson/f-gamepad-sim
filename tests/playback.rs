#![cfg(feature = "embedded")]
use anyhow::Result;
use f_gamepad_sim::{
    JobStatus, Simulator,
    engine::{Input, Output},
    script::State,
};
use std::{
    sync::mpsc::{self, Sender},
    time::Duration,
};
struct NoPad;
impl Input for NoPad {
    fn read(&mut self) -> Result<Option<State>> {
        Ok(None)
    }
}
struct Recorder(Sender<State>);
impl Output for Recorder {
    fn write(&mut self, s: &State) -> Result<()> {
        self.0.send(s.clone())?;
        Ok(())
    }
}
#[test]
fn embedded_playback_and_failure() -> Result<()> {
    let (tx, rx) = mpsc::channel();
    assert!(
        Simulator::builder()
            .hz(0)
            .start_with(NoPad, Recorder(tx.clone()))
            .is_err()
    );
    let sim = Simulator::builder()
        .hz(200)
        .start_with(NoPad, Recorder(tx))?;
    let job = sim.play("2,A\n1,B")?.wait()?;
    assert_eq!(job.status, JobStatus::Completed);
    let states = rx
        .try_iter()
        .map(|s| s.buttons.into_iter().collect::<String>())
        .skip_while(String::is_empty)
        .collect::<Vec<_>>();
    assert!(states.starts_with(&["A".into(), "A".into(), "B".into(), "".into()]));
    let pending = sim.play("500,A")?;
    sim.stop()?;
    assert!(pending.wait().is_err());
    drop(rx);
    let start = std::time::Instant::now();
    while !sim.is_finished() {
        assert!(start.elapsed() < Duration::from_secs(2));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(sim.play("1").is_err());
    assert!(sim.shutdown().is_err());
    Ok(())
}

#[cfg(all(feature = "server", feature = "async", feature = "sync"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn clients_share_one_worker() -> Result<()> {
    use f_gamepad_sim::{Client, Key, Script, blocking};
    let (tx, _rx) = mpsc::channel();
    let sim = Simulator::builder()
        .hz(120)
        .start_with(NoPad, Recorder(tx))?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let router = sim.router();
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let c = Client::at(addr)?;
    assert!(Client::at("192.0.2.1:7878".parse()?).is_err());
    assert!(
        c.play("1,NOPE")
            .await
            .unwrap_err()
            .to_string()
            .contains("400")
    );
    assert!(c.job(100).await.unwrap_err().to_string().contains("404"));
    let script = Script::new().hold(Key::W, 600);
    assert_eq!(c.check(&script).await?, 600);
    let first = c.play_named("long", script).await?;
    let second = c.play("2,B").await?;
    tokio::time::timeout(Duration::from_secs(2), async {
        while c.status().await.unwrap().current.is_none() {
            tokio::time::sleep(Duration::from_millis(5)).await
        }
    })
    .await?;
    assert!(c.status().await?.effective.desktop.keys.contains(&Key::W));
    assert_eq!(c.queue().await?[0].id, second.receipt.id);
    tokio::task::spawn_blocking(move || -> Result<()> {
        let b = blocking::Client::at(addr)?;
        assert_eq!(b.check("2,A")?, 2);
        assert_eq!(b.queue()?.len(), 1);
        assert_eq!(b.status()?.current.unwrap().name, "long");
        b.stop()?;
        assert_eq!(b.play("3,B")?.wait()?.tick, 3);
        Ok(())
    })
    .await??;
    assert!(first.wait().await.is_err());
    assert!(second.wait().await.is_err());
    assert_eq!(
        c.play("1,A").await?.wait().await?.status,
        JobStatus::Completed
    );
    c.stop().await?;
    sim.shutdown()?;
    assert!(c.play("1,A").await.unwrap_err().to_string().contains("503"));
    server.abort();
    Ok(())
}

#[cfg(all(feature = "window", feature = "server", feature = "async"))]
#[tokio::test]
#[ignore = "run on a dedicated Xvfb display"]
async fn focus_guard() -> Result<()> {
    use f_gamepad_sim::{Client, Window};
    use x11rb::{connection::Connection, protocol::xproto::*, wrapper::ConnectionExt as _};
    let (conn, screen) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen].root;
    let create = |title: &str| -> Result<()> {
        let id = conn.generate_id()?;
        conn.create_window(
            0,
            id,
            root,
            0,
            0,
            100,
            100,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &Default::default(),
        )?
        .check()?;
        conn.change_property8(
            PropMode::REPLACE,
            id,
            AtomEnum::WM_NAME,
            AtomEnum::STRING,
            title.as_bytes(),
        )?
        .check()?;
        conn.map_window(id)?.check()?;
        Ok(())
    };
    create("Game")?;
    create("Other")?;
    let game = Window::find("Game")?;
    let other = Window::find("Other")?;
    assert!(Window::find("Gam").is_err());
    game.focus()?;
    game.wait_for_focus()?;
    let (tx, _rx) = mpsc::channel();
    let sim = Simulator::builder()
        .hz(100)
        .start_with(NoPad, Recorder(tx))?;
    sim.play_guarded(&game, "1,A")?.wait()?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let client = Client::at(listener.local_addr()?)?;
    let router = sim.router();
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let job = client.play_guarded(&game, "500,KEY_W").await?;
    tokio::time::timeout(Duration::from_secs(2), async {
        while sim.status().unwrap().effective.desktop.is_idle() {
            tokio::time::sleep(Duration::from_millis(5)).await
        }
    })
    .await?;
    let queued = client.play_guarded(&game, "1,B").await?;
    other.focus()?;
    other.wait_for_focus()?;
    assert!(job.wait().await.is_err());
    assert!(queued.wait().await.is_err());
    assert_eq!(client.job(queued.receipt.id).await?.tick, 0);
    assert_eq!(sim.status()?.effective, State::default());
    create("Game")?;
    assert!(Window::find("Game").is_err());
    assert!(client.play_guarded(&game, "1,B").await.is_err());
    server.abort();
    sim.shutdown()
}
