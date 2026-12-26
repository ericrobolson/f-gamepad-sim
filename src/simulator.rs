use crate::{
    Job, Status,
    engine::{Clock, Engine, Input, Output, Target, Timer},
    linux::{Physical, Virtual},
    script::parse,
};
use anyhow::{Context, Result, ensure};
use std::{
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
struct Real(Instant);
impl Clock for Real {
    fn now(&self) -> Duration {
        self.0.elapsed()
    }
    fn sleep(&mut self, d: Duration) {
        std::thread::sleep(d)
    }
}
pub struct SimulatorBuilder {
    hz: u32,
    merge: bool,
}
impl SimulatorBuilder {
    pub fn hz(mut self, hz: u32) -> Self {
        self.hz = hz;
        self
    }
    pub fn merge(mut self, merge: bool) -> Self {
        self.merge = merge;
        self
    }
    pub fn start(self) -> Result<Simulator> {
        self.validate()?;
        let input = Physical::new(self.merge);
        self.start_with(input, Virtual::open()?)
    }
    fn validate(&self) -> Result<()> {
        ensure!((1..=1000).contains(&self.hz), "hz must be 1..=1000");
        Ok(())
    }
    /// Use custom input and output backends without opening Linux devices.
    pub fn start_with(
        self,
        mut input: impl Input + Send + 'static,
        mut output: impl Output + Send + 'static,
    ) -> Result<Simulator> {
        self.validate()?;
        let hz = self.hz;
        let mut engine = Engine::new(hz);
        engine.tick(&mut input, &mut output)?;
        let shared = Arc::new(Mutex::new(engine));
        let engine = shared.clone();
        let shutdown = Arc::new(AtomicBool::new(false));
        let stop = shutdown.clone();
        let worker =
            thread::Builder::new()
                .name("gamepad".into())
                .spawn(move || -> Result<()> {
                    let mut timer = Timer::default();
                    let mut clock = Real(Instant::now());
                    let result: Result<()> = (|| {
                        while !stop.load(Ordering::Relaxed) {
                            engine.lock().unwrap().tick(&mut input, &mut output)?;
                            if timer.wait(&mut clock, hz) {
                                engine.lock().unwrap().overruns += 1;
                            }
                        }
                        Ok(())
                    })();
                    engine.lock().unwrap().close();
                    // Attempt release even after a read/write failure, retaining the first error.
                    result.and(output.write(&Default::default()))
                })?;
        Ok(Simulator {
            shared,
            shutdown,
            worker: Some(worker),
        })
    }
}

/// Owns the playback thread. Drop stops playback and joins the worker.
pub struct Simulator {
    shared: Arc<Mutex<Engine>>,
    shutdown: Arc<AtomicBool>,
    worker: Option<JoinHandle<Result<()>>>,
}
pub struct Playback<'a> {
    sim: &'a Simulator,
    pub receipt: Job,
}
impl Playback<'_> {
    pub fn wait(&self) -> Result<Job> {
        loop {
            let job = self.sim.job(self.receipt.id)?;
            if job.finished()? {
                return Ok(job);
            }
            thread::sleep(Duration::from_millis(5));
        }
    }
}
impl Simulator {
    pub fn builder() -> SimulatorBuilder {
        SimulatorBuilder {
            hz: 60,
            merge: false,
        }
    }
    pub fn is_finished(&self) -> bool {
        self.worker.as_ref().is_none_or(JoinHandle::is_finished)
    }
    fn engine(&self) -> Result<MutexGuard<'_, Engine>> {
        let guard = self
            .shared
            .lock()
            .map_err(|_| anyhow::anyhow!("playback worker panicked"))?;
        ensure!(!self.is_finished(), "playback worker stopped");
        Ok(guard)
    }
    #[cfg(feature = "server")]
    pub fn router(&self) -> axum::Router {
        crate::api::router(self.shared.clone())
    }
    pub fn play(&self, script: impl AsRef<str>) -> Result<Playback<'_>> {
        self.submit(script.as_ref(), Target::Any)
    }
    #[cfg(feature = "window")]
    pub fn play_guarded(
        &self,
        window: &crate::Window,
        script: impl AsRef<str>,
    ) -> Result<Playback<'_>> {
        self.submit(script.as_ref(), Target::Focused(window.clone()))
    }
    fn submit(&self, script: &str, target: Target) -> Result<Playback<'_>> {
        let runs = parse(script)?;
        let receipt = self.engine()?.submit("inline".into(), runs, target)?;
        Ok(Playback { sim: self, receipt })
    }
    pub fn status(&self) -> Result<Status> {
        Ok(self.engine()?.status())
    }
    pub fn queue(&self) -> Result<Vec<Job>> {
        Ok(self.engine()?.queued().cloned().collect())
    }
    pub fn job(&self, id: u64) -> Result<Job> {
        self.engine()?
            .find(id)
            .cloned()
            .context("unknown or expired job")
    }
    pub fn stop(&self) -> Result<()> {
        self.engine()?.stop();
        Ok(())
    }
    pub fn shutdown(mut self) -> Result<()> {
        self.join()
    }
    fn join(&mut self) -> Result<()> {
        self.shutdown.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            worker
                .join()
                .map_err(|_| anyhow::anyhow!("playback thread panicked"))??;
        }
        Ok(())
    }
}
impl Drop for Simulator {
    fn drop(&mut self) {
        let _ = self.join();
    }
}
