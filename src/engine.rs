use crate::script::{Run, State, merge};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::{collections::VecDeque, time::Duration};

pub trait Input {
    fn read(&mut self) -> Result<Option<State>>;
}
pub trait Output {
    fn write(&mut self, s: &State) -> Result<()>;
}
pub trait Clock {
    fn now(&self) -> Duration;
    fn sleep(&mut self, d: Duration);
}
#[derive(Default)]
pub struct Timer {
    base: Duration,
    n: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JobStatus {
    Queued,
    Running,
    Completed,
    Cancelled,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Status {
    pub hz: u32,
    pub current: Option<Job>,
    pub remaining_seconds: f64,
    pub queue_length: usize,
    pub connected: bool,
    pub effective: State,
    pub overruns: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Job {
    pub id: u64,
    pub name: String,
    pub status: JobStatus,
    pub frames: u64,
    pub tick: u64,
    pub hz: u32,
}
#[cfg(feature = "embedded")]
pub(crate) enum Target {
    Any,
    #[cfg(feature = "window")]
    Focused(crate::Window),
}
#[cfg(feature = "embedded")]
#[derive(Debug)]
pub(crate) enum Rejected {
    Full,
    Closed,
}
#[cfg(feature = "embedded")]
impl std::fmt::Display for Rejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Full => "queue full",
            Self::Closed => "playback worker stopped",
        })
    }
}
#[cfg(feature = "embedded")]
impl std::error::Error for Rejected {}
struct Pending {
    job: Job,
    runs: VecDeque<Run>,
    #[cfg(feature = "window")]
    guard: Option<crate::Window>,
}
#[derive(Default)]
pub struct Engine {
    pub hz: u32,
    pub overruns: u64,
    pub connected: bool,
    pub effective: State,
    next: u64,
    queue: VecDeque<Pending>,
    active: Option<Pending>,
    done: VecDeque<Job>,
    gap: bool,
    #[cfg(feature = "embedded")]
    closed: bool,
}
impl Timer {
    pub fn wait(&mut self, c: &mut impl Clock, hz: u32) -> bool {
        self.n += 1;
        // Round the absolute offset once, even at rates with fractional nanosecond periods.
        let hz = u64::from(hz);
        let offset = |n: u64| {
            let nanos = ((n % hz) * 1_000_000_000 + hz / 2) / hz;
            Duration::new(n / hz, nanos as u32)
        };
        let target = self.base + offset(self.n);
        let now = c.now();
        if now < target {
            c.sleep(target - now);
        }
        let actual = c.now();
        if actual.saturating_sub(target) >= offset(1) || now > target {
            self.base = actual;
            self.n = 0;
            true
        } else {
            false
        }
    }
}
impl Engine {
    pub fn new(hz: u32) -> Self {
        Self {
            hz,
            ..Self::default()
        }
    }
    pub fn enqueue(&mut self, name: String, mut runs: Vec<Run>) -> Job {
        self.next += 1;
        // Rust callers can submit runs directly without going through the parser.
        let frames = runs
            .iter()
            .try_fold(0u64, |sum, run| {
                if run.ticks == 0 {
                    None
                } else {
                    sum.checked_add(run.ticks)
                }
            })
            .filter(|&n| n > 0);
        let job = Job {
            id: self.next,
            name,
            status: if frames.is_some() {
                JobStatus::Queued
            } else {
                JobStatus::Cancelled
            },
            frames: frames.unwrap_or_default(),
            tick: 0,
            hz: self.hz,
        };
        if frames.is_none() {
            self.finish(job.clone(), JobStatus::Cancelled);
            return job;
        }
        runs.dedup_by(|next, previous| {
            if previous.state != next.state {
                return false;
            }
            previous.ticks += next.ticks;
            true
        });
        runs.shrink_to_fit();
        self.queue.push_back(Pending {
            job: job.clone(),
            runs: runs.into(),
            #[cfg(feature = "window")]
            guard: None,
        });
        job
    }
    pub fn status(&self) -> Status {
        let remaining = self.current().map_or(0, |j| j.frames - j.tick);
        Status {
            hz: self.hz,
            current: self.current().cloned(),
            remaining_seconds: remaining as f64 / self.hz as f64,
            queue_length: self.queue.len(),
            connected: self.connected,
            effective: self.effective.clone(),
            overruns: self.overruns,
        }
    }
    #[cfg(feature = "embedded")]
    pub(crate) fn close(&mut self) {
        self.closed = true;
        self.stop();
    }
    #[cfg(feature = "embedded")]
    pub(crate) fn submit(
        &mut self,
        name: String,
        runs: Vec<Run>,
        target: Target,
    ) -> Result<Job, Rejected> {
        if self.closed {
            return Err(Rejected::Closed);
        }
        if self.queue.len() >= 128 {
            return Err(Rejected::Full);
        }
        let job = self.enqueue(name, runs);
        match target {
            Target::Any => {}
            #[cfg(feature = "window")]
            Target::Focused(window) if job.status == JobStatus::Queued => {
                self.queue.back_mut().unwrap().guard = Some(window);
            }
            #[cfg(feature = "window")]
            Target::Focused(_) => {}
        }
        Ok(job)
    }
    pub fn queued(&self) -> impl Iterator<Item = &Job> {
        self.queue.iter().map(|p| &p.job)
    }
    pub fn current(&self) -> Option<&Job> {
        self.active.as_ref().map(|p| &p.job)
    }
    pub fn find(&self, id: u64) -> Option<&Job> {
        self.current()
            .into_iter()
            .chain(self.queued())
            .chain(self.done.iter())
            .find(|j| j.id == id)
    }
    fn finish(&mut self, mut job: Job, status: JobStatus) {
        job.status = status;
        self.done.push_front(job);
        self.done.truncate(1024);
    }
    pub fn stop(&mut self) {
        if let Some(p) = self.active.take() {
            self.finish(p.job, JobStatus::Cancelled);
        }
        while let Some(p) = self.queue.pop_front() {
            self.finish(p.job, JobStatus::Cancelled);
        }
        self.gap = true;
    }
    pub fn tick(&mut self, i: &mut impl Input, o: &mut impl Output) -> Result<()> {
        let physical = i.read()?;
        self.connected = physical.is_some();
        let mut state = physical.unwrap_or_default();
        // An exhausted active job owns its release tick. Never start the next
        // job or report completion until the device has accepted that release.
        let start = !self.gap && self.active.is_none();
        let pending = if start {
            self.queue.front()
        } else {
            self.active.as_ref()
        };
        #[cfg(feature = "window")]
        if let Some(p) = pending
            && !p.runs.is_empty()
            && let Some(window) = &p.guard
            && !window.is_focused().unwrap_or(false)
        {
            o.write(&state)?;
            self.effective = state;
            let cancelled = if start {
                self.queue.pop_front()
            } else {
                self.active.take()
            };
            self.finish(cancelled.unwrap().job, JobStatus::Cancelled);
            return Ok(());
        }
        if let Some(run) = pending.and_then(|p| p.runs.front()) {
            state = merge(state, &run.state);
        }
        o.write(&state)?;

        self.gap = false;
        if start {
            self.active = self.queue.pop_front();
        }
        if let Some(p) = &mut self.active {
            if let Some(run) = p.runs.front_mut() {
                p.job.status = JobStatus::Running;
                p.job.tick += 1;
                run.ticks -= 1;
                if run.ticks == 0 {
                    p.runs.pop_front();
                }
            } else if let Some(finished) = self.active.take() {
                self.finish(finished.job, JobStatus::Completed);
            }
        }
        self.effective = state;
        Ok(())
    }
}
#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;
