use crate::{KeyCode, script};
use std::fmt::{self, Write};

#[derive(Debug, Clone, Copy)]
pub enum Button {
    A,
    B,
    X,
    Y,
    LB,
    RB,
    LSB,
    RSB,
    Start,
    Back,
    Guide,
    Up,
    Down,
    Left,
    Right,
}
#[derive(Debug, Clone, Copy)]
pub enum Mouse {
    Left,
    Right,
    Middle,
    Side,
    Extra,
}

/// Common keyboard shortcuts. Use KeyCode for the full Linux key list.
pub struct Key;
macro_rules! keys {
    ($($key:ident=$code:ident),*)=>{impl Key {$(pub const $key:KeyCode=KeyCode::$code;)*}};
}
keys!(
    A = KEY_A,
    B = KEY_B,
    C = KEY_C,
    D = KEY_D,
    E = KEY_E,
    F = KEY_F,
    G = KEY_G,
    H = KEY_H,
    I = KEY_I,
    J = KEY_J,
    K = KEY_K,
    L = KEY_L,
    M = KEY_M,
    N = KEY_N,
    O = KEY_O,
    P = KEY_P,
    Q = KEY_Q,
    R = KEY_R,
    S = KEY_S,
    T = KEY_T,
    U = KEY_U,
    V = KEY_V,
    W = KEY_W,
    X = KEY_X,
    Y = KEY_Y,
    Z = KEY_Z,
    SPACE = KEY_SPACE,
    ENTER = KEY_ENTER,
    ESC = KEY_ESC,
    TAB = KEY_TAB
);

#[derive(Debug, Clone, Copy)]
pub enum Control {
    Button(Button),
    Key(KeyCode),
    Mouse(Mouse),
    LeftStick(f32, f32),
    RightStick(f32, f32),
    LeftTrigger(f32),
    RightTrigger(f32),
    Move(i32, i32),
    Wheel(i32),
}
impl fmt::Display for Control {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use Control::*;
        match self {
            Button(b) => {
                use crate::Button::*;
                f.write_str(match b {
                    A => "A",
                    B => "B",
                    X => "X",
                    Y => "Y",
                    LB => "LB",
                    RB => "RB",
                    LSB => "LSB",
                    RSB => "RSB",
                    Start => "START",
                    Back => "BACK",
                    Guide => "GUIDE",
                    Up => "U",
                    Down => "D",
                    Left => "L",
                    Right => "R",
                })
            }
            Key(k) => write!(f, "{k:?}"),
            Mouse(m) => {
                use crate::Mouse::*;
                f.write_str(match m {
                    Left => "BTN_LEFT",
                    Right => "BTN_RIGHT",
                    Middle => "BTN_MIDDLE",
                    Side => "BTN_SIDE",
                    Extra => "BTN_EXTRA",
                })
            }
            LeftStick(x, y) => write!(f, "LS({x},{y})"),
            RightStick(x, y) => write!(f, "RS({x},{y})"),
            LeftTrigger(x) => write!(f, "LT({x})"),
            RightTrigger(x) => write!(f, "RT({x})"),
            Move(x, y) => write!(f, "MOVE({x},{y})"),
            Wheel(x) => write!(f, "WHEEL({x})"),
        }
    }
}
pub trait Chord {
    fn append(self, script: &mut String);
}
macro_rules! input {
    ($ty:ty,$variant:ident) => {
        impl From<$ty> for Control {
            fn from(v: $ty) -> Self {
                Self::$variant(v)
            }
        }
        impl Chord for $ty {
            fn append(self, s: &mut String) {
                Control::from(self).append(s)
            }
        }
    };
}
input!(Button, Button);
input!(KeyCode, Key);
input!(Mouse, Mouse);
impl Chord for Control {
    fn append(self, s: &mut String) {
        write!(s, ",{self}").unwrap()
    }
}
impl<T: Into<Control>, const N: usize> Chord for [T; N] {
    fn append(self, s: &mut String) {
        for v in self {
            v.into().append(s)
        }
    }
}

/// Builds TAS text. Validation uses the same parser as the CLI at check or playback time.
#[derive(Default, Debug, Clone)]
#[must_use]
pub struct Script(String);
impl Script {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn hold(mut self, controls: impl Chord, ticks: u64) -> Self {
        write!(self.0, "{ticks}").unwrap();
        controls.append(&mut self.0);
        self.0.push('\n');
        self
    }
    pub fn wait(self, ticks: u64) -> Self {
        self.hold([] as [Control; 0], ticks)
    }
    /// One tick down, then one released tick so repeated presses stay distinct.
    pub fn press(self, controls: impl Chord) -> Self {
        self.hold(controls, 1).wait(1)
    }
    pub fn click(self, button: Mouse) -> Self {
        self.press(button)
    }
    pub fn move_mouse(self, x: i32, y: i32) -> Self {
        self.hold(Control::Move(x, y), 1)
    }
    pub fn check(&self) -> anyhow::Result<Vec<script::Run>> {
        script::parse(&self.0)
    }
}
impl AsRef<str> for Script {
    fn as_ref(&self) -> &str {
        &self.0
    }
}
impl fmt::Display for Script {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
