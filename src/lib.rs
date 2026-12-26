//! Script a Linux gamepad, keyboard and mouse using a local server or embedded playback.
#[cfg(feature = "server")]
pub mod api;
mod builder;
pub mod engine;
#[cfg(feature = "embedded")]
pub mod linux;
pub mod script;
pub use builder::{Button, Chord, Control, Key, Mouse, Script};
pub use engine::{Job, JobStatus, Status};
pub use evdev::KeyCode;
#[cfg(feature = "embedded")]
mod simulator;
#[cfg(feature = "embedded")]
pub use simulator::{Playback, Simulator, SimulatorBuilder};
#[cfg(feature = "window")]
mod window;
#[cfg(feature = "window")]
pub use window::Window;
#[cfg(feature = "async")]
mod client;
#[cfg(any(feature = "async", feature = "sync"))]
mod transport;
#[cfg(feature = "async")]
pub use client::{Client, JobHandle};
#[cfg(feature = "sync")]
/// Blocking client for synchronous code. Use [the async client](crate) inside Tokio.
pub mod blocking;

#[cfg(any(feature = "embedded", feature = "async", feature = "sync"))]
impl Job {
    fn finished(&self) -> anyhow::Result<bool> {
        match self.status {
            JobStatus::Queued | JobStatus::Running => Ok(false),
            JobStatus::Completed => Ok(true),
            JobStatus::Cancelled => anyhow::bail!("job {} cancelled", self.id),
        }
    }
}
