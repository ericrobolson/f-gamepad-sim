use super::*;
use crate::script::parse;
#[derive(Default)]
struct Fake(Duration);
impl Clock for Fake {
    fn now(&self) -> Duration {
        self.0
    }
    fn sleep(&mut self, d: Duration) {
        self.0 += d
    }
}
#[test]
fn deadlines() {
    for hz in [60, 90, 120] {
        let mut timer = Timer::default();
        let mut c = Fake::default();
        for _ in 0..hz {
            c.0 += Duration::from_micros(30);
            assert!(!timer.wait(&mut c, hz));
        }
        assert_eq!(c.0, Duration::from_secs(1));
        c.0 += Duration::from_secs(1);
        assert!(timer.wait(&mut c, hz));
        assert!(!timer.wait(&mut c, hz));
    }
}
struct Pad(Option<State>);
impl Input for Pad {
    fn read(&mut self) -> Result<Option<State>> {
        Ok(self.0.clone())
    }
}
#[derive(Default)]
struct Recorder(Vec<State>);
impl Output for Recorder {
    fn write(&mut self, s: &State) -> Result<()> {
        self.0.push(s.clone());
        Ok(())
    }
}
#[test]
fn timeline() {
    let mut e = Engine::default();
    let mut out = Recorder::default();
    e.enqueue("first".into(), parse("1,A,B,X\n2\n1,A").unwrap());
    e.enqueue("next".into(), parse("1,A\n1,A,B").unwrap());
    for _ in 0..8 {
        e.tick(&mut Pad(None), &mut out).unwrap();
    }
    assert_eq!(
        out.0
            .iter()
            .map(|s| s.buttons.iter().cloned().collect::<String>())
            .collect::<Vec<_>>(),
        ["ABX", "", "", "A", "", "A", "AB", ""]
    );
    assert_eq!(e.done.len(), 2);
}
#[test]
fn cancellation_and_disconnect() {
    let mut e = Engine::default();
    let mut out = Recorder::default();
    let mut pad = Pad(Some(parse("1,Y").unwrap().remove(0).state));
    for _ in 0..2 {
        e.enqueue("test".into(), parse("9,A").unwrap());
    }
    e.tick(&mut pad, &mut out).unwrap();
    e.stop();
    e.tick(&mut pad, &mut out).unwrap();
    assert_eq!(out.0[1], pad.0.unwrap());
    assert_eq!(
        e.done
            .iter()
            .filter(|j| j.status == JobStatus::Cancelled)
            .count(),
        2
    );
    e.tick(&mut Pad(None), &mut out).unwrap();
    assert_eq!(e.effective, State::default());
}

#[test]
fn reconnect_keeps_playing() {
    let mut e = Engine::new(60);
    let mut pad = Pad(Some(parse("1,B").unwrap().remove(0).state));
    let mut out = Recorder::default();
    e.enqueue("hold".into(), parse("3,A").unwrap());
    for connected in [true, false, true] {
        pad.0 = connected.then(|| parse("1,B").unwrap().remove(0).state);
        e.tick(&mut pad, &mut out).unwrap();
        assert_eq!(e.connected, connected);
        assert_eq!(e.effective.buttons.contains("B"), connected);
        assert!(e.effective.buttons.contains("A"));
    }
    e.tick(&mut pad, &mut out).unwrap();
    assert_eq!(e.effective, pad.0.unwrap());
}
#[test]
fn no_lost_time_on_long_timelines() {
    let mut t = Timer {
        base: Duration::ZERO,
        n: 9_000_000_000,
    };
    let mut c = Fake(Duration::from_secs(150_000_000));
    assert!(!t.wait(&mut c, 60));
    assert_eq!(
        c.0,
        Duration::from_secs(150_000_000) + Duration::from_nanos(16_666_667)
    );
}

struct Broken;
impl Output for Broken {
    fn write(&mut self, _: &State) -> Result<()> {
        anyhow::bail!("device gone")
    }
}

#[test]
fn failed_writes_preserve_job_progress_and_release() {
    let mut e = Engine::new(60);
    let id = e.enqueue("test".into(), parse("1,A\n1,B").unwrap()).id;
    let mut pad = Pad(None);
    let mut out = Recorder::default();
    for (tick, key) in ["A", "B"].into_iter().enumerate() {
        assert!(e.tick(&mut pad, &mut Broken).is_err());
        assert_eq!(e.find(id).unwrap().tick, tick as u64);
        e.tick(&mut pad, &mut out).unwrap();
        assert!(e.effective.buttons.contains(key));
    }
    assert!(e.tick(&mut pad, &mut Broken).is_err());
    assert_eq!(e.find(id).unwrap().status, JobStatus::Running);
    e.tick(&mut pad, &mut out).unwrap();
    assert_eq!(e.find(id).unwrap().status, JobStatus::Completed);
}

#[test]
fn invalid_direct_submissions_do_not_break_playback() {
    let mut e = Engine::new(60);
    for runs in [
        vec![],
        vec![Run {
            ticks: 0,
            state: State::default(),
        }],
        vec![
            Run {
                ticks: u64::MAX,
                state: State::default(),
            },
            Run {
                ticks: 1,
                state: State::default(),
            },
        ],
    ] {
        let job = e.enqueue("invalid".into(), runs);
        assert_eq!(job.status, JobStatus::Cancelled);
        assert_eq!(e.find(job.id).unwrap().status, JobStatus::Cancelled);
    }
    assert_eq!(e.queued().count(), 0);
}

#[test]
fn adjacent_identical_states_use_one_run() {
    let mut e = Engine::new(60);
    let job = e.enqueue("repeat".into(), parse("1,A\n2,A\n1\n1").unwrap());
    assert_eq!(job.frames, 5);
    assert_eq!(e.queue[0].runs.len(), 2);
    assert_eq!(e.queue[0].runs[0].ticks, 3);
}
