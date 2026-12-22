use crate::script::State;

use crate::{
    engine::{Input, Output},
    script::{Desktop, KEYBOARD, KEYS, MOUSE_BUTTONS},
};
use anyhow::{Context, Result};
use evdev::{
    AbsInfo, AbsoluteAxisCode as Axis, AttributeSet, BusType, Device, EventType, InputEvent,
    InputId, KeyCode as Key, RelativeAxisCode as Rel, UinputAbsSetup, uinput::VirtualDevice,
};
use std::time::{Duration, Instant};

const NAME: &str = "f-gamepad-sim Xbox One S";
const BUTTONS: [Key; 11] = [
    Key::BTN_SOUTH,
    Key::BTN_EAST,
    Key::BTN_NORTH,
    Key::BTN_WEST,
    Key::BTN_TL,
    Key::BTN_TR,
    Key::BTN_THUMBL,
    Key::BTN_THUMBR,
    Key::BTN_START,
    Key::BTN_SELECT,
    Key::BTN_MODE,
];
const AXES: [Axis; 8] = [
    Axis::ABS_X,
    Axis::ABS_Y,
    Axis::ABS_Z,
    Axis::ABS_RX,
    Axis::ABS_RY,
    Axis::ABS_RZ,
    Axis::ABS_HAT0X,
    Axis::ABS_HAT0Y,
];
fn axes(s: &State) -> [i32; 8] {
    let stick = |x: f32| (x * if x < 0. { 32768. } else { 32767. }).round() as i32;
    let trigger = |x: f32| (x * 1023.).round() as i32;
    let key = |k: &str| i32::from(s.buttons.contains(k));
    let [[x, y], [u, v]] = s.sticks.map(Option::unwrap_or_default);
    [
        stick(x),
        stick(-y),
        trigger(s.triggers[0]),
        stick(u),
        stick(-v),
        trigger(s.triggers[1]),
        key("R") - key("L"),
        key("D") - key("U"),
    ]
}
fn decode([x, y, l, u, v, r, h, k]: [i32; 8]) -> State {
    let stick = |n: i32| n as f32 / if n < 0 { 32768. } else { 32767. };
    let mut state = State {
        sticks: [Some([stick(x), -stick(y)]), Some([stick(u), -stick(v)])],
        triggers: [l as f32 / 1023., r as f32 / 1023.],
        ..State::default()
    };
    for (n, d) in [(h, "R"), (-h, "L"), (k, "D"), (-k, "U")] {
        if n > 0 {
            state.buttons.insert(d.into());
        }
    }
    state
}

const RELATIVE: [Rel; 3] = [Rel::REL_X, Rel::REL_Y, Rel::REL_WHEEL];

fn desktop_events(old: &Desktop, new: &Desktop) -> (Vec<InputEvent>, Vec<InputEvent>) {
    let (mut keyboard, mut mouse) = (Vec::new(), Vec::new());
    for (keys, value) in [
        (old.keys.difference(&new.keys), 0),
        (new.keys.difference(&old.keys), 1),
    ] {
        for key in keys {
            let events = if KEYBOARD.contains(key) {
                &mut keyboard
            } else {
                &mut mouse
            };
            events.push(InputEvent::new(EventType::KEY.0, key.0, value));
        }
    }
    let [x, y] = new.movement;
    for (axis, value) in RELATIVE.into_iter().zip([x, y, new.wheel]) {
        if value != 0 {
            mouse.push(InputEvent::new(EventType::RELATIVE.0, axis.0, value));
        }
    }
    (keyboard, mouse)
}

struct Devices {
    keyboard: VirtualDevice,
    mouse: VirtualDevice,
    previous: Desktop,
}
impl Devices {
    fn open() -> Result<Self> {
        let keyboard = VirtualDevice::builder()?
            .name("f-gamepad-sim Keyboard")
            .with_keys(&AttributeSet::from_iter(
                (KEYBOARD.start().0..=KEYBOARD.end().0).map(Key),
            ))?
            .build()?;
        let mouse = VirtualDevice::builder()?
            .name("f-gamepad-sim Mouse")
            .with_keys(&AttributeSet::from_iter(MOUSE_BUTTONS))?
            .with_relative_axes(&AttributeSet::from_iter(RELATIVE))?
            .build()?;
        Ok(Self {
            keyboard,
            mouse,
            previous: Desktop::default(),
        })
    }

    fn write(&mut self, state: &Desktop) -> Result<()> {
        let (keyboard, mouse) = desktop_events(&self.previous, state);
        if !keyboard.is_empty() {
            self.keyboard.emit(&keyboard)?;
        }
        if !mouse.is_empty() {
            self.mouse.emit(&mouse)?;
        }
        self.previous.clone_from(state);
        Ok(())
    }
}
pub struct Virtual {
    pad: VirtualDevice,
    devices: Devices,
}
impl Virtual {
    pub fn open() -> Result<Self> {
        let mut keys = AttributeSet::new();
        for k in BUTTONS {
            keys.insert(k);
        }
        let mut b = VirtualDevice::builder()
            .context("opening /dev/uinput, check write permissions")?
            .name(NAME)
            .input_id(InputId::new(BusType::BUS_USB, 0x045e, 0x02ea, 0x0301))
            .with_keys(&keys)?;
        for (i, axis) in AXES.into_iter().enumerate() {
            let (min, max) = match i {
                2 | 5 => (0, 1023),
                6 | 7 => (-1, 1),
                _ => (-32768, 32767),
            };
            b = b.with_absolute_axis(&UinputAbsSetup::new(
                axis,
                AbsInfo::new(0, min, max, 0, 0, 0),
            ))?;
        }
        Ok(Self {
            pad: b.build()?,
            devices: Devices::open()?,
        })
    }
}
impl Output for Virtual {
    fn write(&mut self, s: &State) -> Result<()> {
        let buttons = BUTTONS.into_iter().zip(KEYS).map(|(k, name)| {
            InputEvent::new(EventType::KEY.0, k.0, s.buttons.contains(name) as i32)
        });
        let axes = AXES
            .into_iter()
            .zip(axes(s))
            .map(|(a, v)| InputEvent::new(EventType::ABSOLUTE.0, a.0, v));
        self.devices.write(&s.desktop)?;
        self.pad.emit(&buttons.chain(axes).collect::<Vec<_>>())?;
        Ok(())
    }
}
impl Drop for Virtual {
    fn drop(&mut self) {
        let _ = self.write(&State::default());
    }
}

pub struct Physical {
    pad: Option<Device>,
    retry: Option<Instant>,
}
impl Physical {
    pub fn new(merge: bool) -> Self {
        Self {
            pad: None,
            retry: merge.then(Instant::now),
        }
    }
    fn try_connect(&mut self, now: Instant, open: impl FnOnce() -> Result<Option<Device>>) {
        if self.pad.is_some() || !self.retry.is_some_and(|deadline| now >= deadline) {
            return;
        }
        self.retry = Some(now + Duration::from_secs(1));
        match open() {
            Ok(pad) => self.pad = pad,
            Err(err) => tracing::warn!("Xbox pad unavailable, retrying in one second: {err:#}"),
        }
    }

    fn connect() -> Result<Option<Device>> {
        for entry in std::fs::read_dir("/sys/class/input")?.flatten() {
            let path = entry.path();
            if !entry.file_name().as_encoded_bytes().starts_with(b"event") {
                continue;
            }
            let read = |field: &str| {
                std::fs::read_to_string(path.join("device").join(field)).unwrap_or_default()
            };
            if read("id/vendor").trim() != "045e"
                || read("id/product").trim() != "02ea"
                || read("name").trim() == NAME
            {
                continue;
            }
            let node = std::path::Path::new("/dev/input").join(entry.file_name());
            let mut pad = Device::open(&node).with_context(|| {
                format!(
                    "opening {}, check input permissions or use --no-merge",
                    node.display()
                )
            })?;
            // A reconnect may reuse an event number between discovery and open.
            let id = pad.input_id();
            if id.vendor() != 0x045e || id.product() != 0x02ea || pad.name() == Some(NAME) {
                continue;
            }
            pad.grab()
                .context("cannot grab Xbox pad, close competing software or use --no-merge")?;
            tracing::info!("merged {}", node.display());
            return Ok(Some(pad));
        }
        Ok(None)
    }
}
fn sample(pad: &Device) -> std::io::Result<State> {
    let keys = pad.get_key_state()?;
    let abs = pad.get_abs_state()?;
    let mut state = decode(AXES.map(|a| abs[a.0 as usize].value));
    for (k, name) in BUTTONS.into_iter().zip(KEYS) {
        if keys.contains(k) {
            state.buttons.insert(name.into());
        }
    }
    Ok(state)
}
impl Input for Physical {
    fn read(&mut self) -> Result<Option<State>> {
        self.try_connect(Instant::now(), Self::connect);
        let Some(pad) = &self.pad else {
            return Ok(None);
        };
        match sample(pad) {
            Ok(s) => Ok(Some(s)),
            Err(e) if e.raw_os_error() == Some(libc::ENODEV) => {
                tracing::info!("Xbox pad disconnected");
                self.pad = None;
                Ok(None)
            }
            Err(e) => Err(e.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mixed_events() {
        let script = crate::script::parse("2,A,key_w,btn_left,move(3,-2),wheel(1)").unwrap();
        let merged = crate::script::merge(State::default(), &script[0].state);
        assert!(merged.buttons.contains("A"));
        let held = &merged.desktop;
        let idle = Desktop::default();
        let (keyboard, mouse) = desktop_events(&idle, held);
        let key = |code: Key, value| InputEvent::new(EventType::KEY.0, code.0, value);
        let rel = |code: Rel, value| InputEvent::new(EventType::RELATIVE.0, code.0, value);
        assert_eq!(keyboard, [key(Key::KEY_W, 1)]);
        assert_eq!(
            mouse,
            [
                key(Key::BTN_LEFT, 1),
                rel(Rel::REL_X, 3),
                rel(Rel::REL_Y, -2),
                rel(Rel::REL_WHEEL, 1)
            ]
        );
        assert_eq!(desktop_events(held, held), (vec![], mouse[1..].to_vec()));
        assert_eq!(
            desktop_events(held, &idle),
            (vec![key(Key::KEY_W, 0)], vec![key(Key::BTN_LEFT, 0)])
        );
    }
    #[test]
    fn roundtrip() {
        let s = crate::script::parse("1,U,R,LS(-1,1),RS(1,-1),LT(0.5),RT")
            .unwrap()
            .remove(0)
            .state;
        let a = axes(&s);
        assert_eq!(a, [-32768, -32768, 512, 32767, 32767, 1023, 1, -1]);
        let d = decode(a);
        assert_eq!(s.buttons, d.buttons);
        assert_eq!(s.sticks, d.sticks);
        assert!((s.triggers[0] - d.triggers[0]).abs() < 0.001);
        assert_eq!(axes(&State::default()), [0; 8]);
    }
}

#[cfg(test)]
mod hotplug_tests {
    use super::*;
    #[test]
    fn retry_after_failed_grab() {
        let mut p = Physical::new(true);
        let now = Instant::now();
        let mut calls = 0;
        let mut open = || {
            calls += 1;
            if calls == 1 {
                anyhow::bail!("busy")
            }
            Ok(None)
        };
        p.try_connect(now, &mut open);
        p.try_connect(now + Duration::from_millis(500), &mut open);
        p.try_connect(now + Duration::from_secs(1), &mut open);
        assert_eq!(calls, 2);
        assert!(p.pad.is_none());
    }
}
