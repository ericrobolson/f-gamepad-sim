#![cfg(feature = "embedded")]
use anyhow::{Context, Result};
use f_gamepad_sim::{Button, KeyCode, Script, Simulator};
use std::{
    thread,
    time::{Duration, Instant},
};
#[test]
#[ignore = "creates system-wide Linux devices and emits one gamepad press"]
fn real_controller() -> Result<()> {
    let name = "f-gamepad-sim Xbox One S";
    let find = || evdev::enumerate().find(|(_, d)| d.name() == Some(name));
    anyhow::ensure!(find().is_none(), "stop existing simulator first");
    let sim = Simulator::builder().merge(false).start()?;
    let start = Instant::now();
    let mut pad = loop {
        if let Some((_, pad)) = find() {
            break pad;
        }
        anyhow::ensure!(
            start.elapsed() < Duration::from_secs(3),
            "cannot read new controller"
        );
        thread::sleep(Duration::from_millis(50));
    };
    pad.set_nonblocking(true)?;
    sim.play(Script::new().hold(Button::A, 3))?.wait()?;
    let events = pad
        .fetch_events()
        .context("expected gamepad events")?
        .filter(|e| {
            e.event_type() == evdev::EventType::KEY && e.code() == KeyCode::BTN_SOUTH.code()
        })
        .map(|e| e.value())
        .collect::<Vec<_>>();
    assert_eq!(events, [1, 0]);
    sim.shutdown()
}
