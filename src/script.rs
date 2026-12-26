use anyhow::{Context, Result, ensure};
use evdev::KeyCode;
use serde::{Deserialize, Serialize, Serializer};
use std::collections::BTreeSet;

pub(crate) const MOUSE_BUTTONS: [KeyCode; 5] = [
    KeyCode::BTN_LEFT,
    KeyCode::BTN_RIGHT,
    KeyCode::BTN_MIDDLE,
    KeyCode::BTN_SIDE,
    KeyCode::BTN_EXTRA,
];
pub(crate) const KEYBOARD: std::ops::RangeInclusive<KeyCode> = KeyCode::KEY_ESC..=KeyCode::KEY_F24;

fn read_keys<'de, D: serde::Deserializer<'de>>(d: D) -> Result<BTreeSet<KeyCode>, D::Error> {
    Vec::<String>::deserialize(d)?
        .iter()
        .map(|name| name.parse().map_err(serde::de::Error::custom))
        .collect()
}

fn key_names<S: Serializer>(keys: &BTreeSet<KeyCode>, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_seq(keys.iter().map(|k| format!("{k:?}")))
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
pub struct Desktop {
    #[serde(serialize_with = "key_names", deserialize_with = "read_keys")]
    pub keys: BTreeSet<KeyCode>,
    pub movement: [i32; 2],
    pub wheel: i32,
}
impl Desktop {
    pub fn is_idle(&self) -> bool {
        self.keys.is_empty() && self.movement == [0, 0] && self.wheel == 0
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
pub struct State {
    #[serde(default, skip_serializing_if = "Desktop::is_idle")]
    pub desktop: Desktop,
    pub buttons: BTreeSet<String>,
    pub sticks: [Option<[f32; 2]>; 2],
    pub triggers: [f32; 2],
}
#[derive(Debug, Clone, Serialize)]
pub struct Run {
    pub ticks: u64,
    pub state: State,
}

pub const KEYS: [&str; 15] = [
    "A", "B", "X", "Y", "LB", "RB", "LSB", "RSB", "START", "BACK", "GUIDE", "U", "D", "L", "R",
];
const OPPOSITES: [(&str, &str); 2] = [("L", "R"), ("U", "D")];

fn line(s: &str) -> Result<Run> {
    let mut inside = false;
    let mut fields = s
        .split(|c| match c {
            '(' => {
                inside = true;
                false
            }
            ')' => {
                inside = false;
                false
            }
            _ => c == ',' && !inside,
        })
        .map(str::trim);
    let ticks = fields
        .next()
        .unwrap()
        .parse::<u64>()
        .context("expected a tick count")?;
    ensure!(ticks > 0, "duration must be positive");
    let mut state = State::default();
    let mut seen = BTreeSet::new();
    for field in fields {
        let (key, args) = match field.split_once('(') {
            Some((key, rest)) => (
                key.trim(),
                Some(rest.strip_suffix(')').context("missing )")?),
            ),
            None => (field, None),
        };
        ensure!(seen.insert(key), "duplicate {key}");
        let number = |v: &str, min: f32| -> Result<f32> {
            let n = v
                .trim()
                .parse::<f32>()
                .with_context(|| format!("invalid value in {field}"))?;
            ensure!((min..=1.).contains(&n), "out of range: {field}");
            Ok(n)
        };
        let delta = |v: &str| {
            v.trim()
                .parse::<i32>()
                .with_context(|| format!("expected integer in {field}"))
        };
        match key {
            "MOVE" => {
                let (x, y) = args
                    .and_then(|a| a.split_once(','))
                    .context("expected MOVE(dx,dy)")?;
                state.desktop.movement = [delta(x)?, delta(y)?];
            }
            "WHEEL" => state.desktop.wheel = delta(args.context("expected WHEEL(steps)")?)?,
            k if k.starts_with("KEY_") || k.starts_with("BTN_") => {
                let code = k
                    .parse::<KeyCode>()
                    .with_context(|| format!("unknown key {k}"))?;
                ensure!(
                    args.is_none() && (KEYBOARD.contains(&code) || MOUSE_BUTTONS.contains(&code)),
                    "invalid input '{field}'"
                );
                ensure!(state.desktop.keys.insert(code), "duplicate {key}");
            }
            "LT" | "RT" => {
                state.triggers[usize::from(key == "RT")] = number(args.unwrap_or("1"), 0.)?
            }
            "LS" | "RS" => {
                let (x, y) = args
                    .and_then(|a| a.split_once(','))
                    .context("expected stick(x,y)")?;
                state.sticks[usize::from(key == "RS")] = Some([number(x, -1.)?, number(y, -1.)?]);
            }
            _ => {
                ensure!(
                    KEYS.contains(&key) && args.is_none(),
                    "invalid input '{field}'"
                );
                state.buttons.insert(key.into());
            }
        }
    }
    for (a, b) in OPPOSITES {
        ensure!(
            !(seen.contains(a) && seen.contains(b)),
            "conflicting {a},{b}"
        );
    }
    Ok(Run { ticks, state })
}
pub fn parse(s: &str) -> Result<Vec<Run>> {
    let mut runs = vec![];
    let mut total = 0u64;
    for (i, raw) in s.lines().enumerate() {
        let text = raw.split('#').next().unwrap().trim();
        if text.is_empty() {
            continue;
        }
        let run = line(&text.to_ascii_uppercase())
            .map_err(|e| anyhow::anyhow!("line {}: {e:#}", i + 1))?;
        total = total
            .checked_add(run.ticks)
            .with_context(|| format!("line {}: duration overflow", i + 1))?;
        runs.push(run);
    }
    ensure!(!runs.is_empty(), "empty script");
    Ok(runs)
}
pub fn merge(mut physical: State, script: &State) -> State {
    for (a, b) in OPPOSITES {
        if script.buttons.contains(a) || script.buttons.contains(b) {
            physical.buttons.remove(a);
            physical.buttons.remove(b);
        }
    }
    physical.desktop.clone_from(&script.desktop);
    physical.buttons.extend(script.buttons.iter().cloned());
    for i in 0..2 {
        physical.sticks[i] = script.sticks[i].or(physical.sticks[i]);
        physical.triggers[i] = script.triggers[i].max(physical.triggers[i]);
    }
    physical
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chords_and_waits() {
        let runs = parse("# tap\n 1,a, B,x # chord\n2\n1,A").unwrap();
        assert_eq!(runs.len(), 3);
        assert_eq!(runs[0].state.buttons.len(), 3);
        assert_eq!(runs[1].ticks, 2);
        assert_eq!(runs[1].state, State::default());
        assert!(runs[2].state.buttons.contains("A"));
    }
    #[test]
    fn invalid() {
        for bad in [
            "0",
            "-1",
            "1,C",
            "1,KEY_FAKE",
            "1,KEY_W,key_w",
            "1,BTN_SOUTH",
            "1,BTN_LEFT(1)",
            "1,MOVE(2)",
            "1,MOVE(2,1.5)",
            "1,WHEEL(1,2)",
            "1,L,R",
            "1,U,D",
            "1,a,A",
            "1,RT,rt(0)",
            "1,lt(-1)",
            "1,LS(0,2)",
            "1,RS(NaN,0)",
            "1,LS(0)",
            "1,",
            "1,RS((0,0))",
            "18446744073709551615",
        ] {
            assert!(
                parse(&format!("1\n{bad}"))
                    .unwrap_err()
                    .to_string()
                    .contains("line 2"),
                "{bad}"
            );
        }
        assert!(parse("# empty").is_err());
    }
    #[test]
    fn analog_and_merge() {
        let p = parse("1,A,U,L,LS(1,0),RS(0,1),RT(0.7)")
            .unwrap()
            .remove(0)
            .state;
        let s = parse("1,B,D,LS(0, 0),LT,RT(0.5)").unwrap().remove(0).state;
        let m = merge(p, &s);
        assert_eq!(
            m.buttons,
            BTreeSet::from(["A", "B", "D", "L"].map(String::from))
        );
        assert_eq!(m.sticks, [Some([0., 0.]), Some([0., 1.])]);
        assert_eq!(m.triggers, [1., 0.7]);
    }
}
