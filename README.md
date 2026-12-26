# f-gamepad-sim

Control a virtual Xbox controller, keyboard and mouse on Linux from the CLI or a Rust app. Use the local server to share a queue across apps, or [embed the simulator](#embedded-playback) in one process. Input is system-wide. Start the server or embedded simulator before opening a game and select its controller in the game settings.

## Quick start

Use a current stable Rust toolchain with edition 2024 support. The server needs write access to `/dev/uinput` and read access to the Xbox event node for merging. Check with `test -w /dev/uinput` and `ls -l /dev/input/by-id/*event-joystick`. If uinput is missing, load the kernel module with `sudo modprobe uinput`. Use per-user device ACLs if needed. Run the simulator as your regular user.

```sh
make build
make run                       # foreground, 60 Hz, automatic merging
# Alternatively, start with custom options
make run ARGS="serve --hz 120 --no-merge"
```

In another terminal in this directory, use the debug binary or run `make install` to copy the release binary to `~/bin/f-gamepad-sim`.

```sh
pad=./target/debug/f-gamepad-sim
$pad check examples/combo.tas
$pad preview examples/combo.tas
$pad run examples/analog.tas --wait
$pad play '3,A,B,X'
printf '1,A\n2\n1,B\n' | $pad run -
$pad status
$pad queue
$pad stop
```

`check` and `preview` work offline. Preview prints one JSON object per tick, starting at zero. All file arguments accept `-` for stdin. Play and run print a job receipt immediately. With `--wait` they also wait for completion and exit unsuccessfully on cancellation. Interrupting a client leaves the job running. Use `stop` to cancel active and queued scripts, clearing scripted input at the next tick. Ctrl-C in the server releases the physical controller and removes the virtual devices.

## Use from Rust

Add the GitHub dependency to your app's `Cargo.toml`. The package is `f-gamepad-sim` and the Rust import is `f_gamepad_sim`. To pin a specific commit, replace `branch = "main"` with `rev = "<commit SHA>"`.

```toml
[dependencies]
f-gamepad-sim = { git = "https://github.com/ericrobolson/f-gamepad-sim", branch = "main", default-features = false, features = ["sync"] }
anyhow = "1"
```

| Feature | What it enables |
| --- | --- |
| None | Build and validate scripts offline with `Script` or `script::parse`. Linux key names come from evdev. |
| `sync` | `blocking::Client` for synchronous applications |
| `async` | `Client` for Tokio applications |
| `embedded` | `Simulator` with its own playback thread and devices |
| `server` | Embedded playback plus the Axum router |
| `cli` (default) | Command-line binary, async client and server |
| `window` | X11 lookup, activation and focus guards. Combine with a client, embedded mode or the CLI. |

### Blocking client

Start `f-gamepad-sim serve` first. Only the server needs device permissions. Use this client outside async runtimes.

```rust
use f_gamepad_sim::{Button, Script, blocking::Client};

fn main() -> anyhow::Result<()> {
    let pad = Client::new();
    let combo = Script::new()
        .hold([Button::X, Button::Y], 3)
        .wait(2)
        .press(Button::A);
    combo.check()?; // Local validation
    let handle = pad.play_named("combo", combo)?;
    println!("Queued job {}", handle.receipt.id);
    let job = handle.wait()?;
    println!("Completed {} ticks", job.tick);
    Ok(())
}
```

Both clients accept TAS text or a `Script`. Use `check` for server-side validation, `status` for a snapshot, `queue` for pending jobs and `job(id)` for a single receipt. `wait` returns a completed `Job` or an error on cancellation, expiration or request failure. Dropping the handle leaves playback running. **`stop()` cancels all clients' jobs.**

`Client::new()` uses `127.0.0.1:7878`. Both clients accept another loopback socket address with `Client::at("127.0.0.1:9000".parse()?)?`. Each request has a ten-second timeout. Waiting for a job has no overall deadline.

### Async client

Replace `sync` with `async` and add `tokio = { version = "1", features = ["macros", "rt"] }` to the app's dependencies.

```rust
use f_gamepad_sim::Client;

#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    let pad = Client::new();
    pad.play("3,A\n2\n3,B").await?.wait().await?;
    println!("{} jobs pending", pad.status().await?.queue_length);
    Ok(())
}
```

### Embedded playback

Use `features = ["embedded"]` to run without a server or a listening socket. The app needs the same device permissions as the CLI server. Embedded mode defaults to 60 Hz with physical merging off. Set `.merge(true)` to grab a matching controller.

```rust
use f_gamepad_sim::{Button, Script, Simulator};

fn main() -> anyhow::Result<()> {
    let sim = Simulator::builder().hz(120).merge(false).start()?;
    sim.play(Script::new().hold(Button::A, 6))?.wait()?;
    sim.shutdown()
}
```

Keep the simulator alive while the game uses its devices. Dropping it stops and joins the worker. Use `shutdown()` to surface worker errors. For custom backends, pass implementations of `engine::Input` and `engine::Output` to `start_with`. With `server`, `sim.router()` shares this worker's queue. Bind it only to loopback and shut down the HTTP listener with the simulator.

### Building input sequences

`hold` takes a single input or a chord and a positive duration in ticks. Each step replaces the entire scripted state. `press` and `click` each add one tick down and one tick released. `move_mouse` lasts one tick. Use `Control` to mix devices or add analog values.

```rust
use f_gamepad_sim::{Button, Control, Key, KeyCode, Mouse, Script};

fn main() -> anyhow::Result<()> {
    let script = Script::new()
        .hold([KeyCode::KEY_LEFTSHIFT, Key::W], 30)
        .hold([Button::A.into(), Control::LeftStick(0.5, 0.0)], 3)
        .move_mouse(12, -4)
        .click(Mouse::Left);
    script.check()?;
    print!("{script}");
    Ok(())
}
```

This example only prints TAS text. The parser checks durations, conflicting inputs and analog ranges at validation or submission time. Use `KeyCode` for Linux key names beyond the `Key` shortcuts.

## X11 window selection

Build both the server and client with `window`. Run these in separate terminals on the same X11 display.

```sh
cargo run --features window -- serve --no-merge
cargo run --features window -- play '3,A' --window 'My Game' --wait
```

`run` also accepts `--window`. The CLI requests focus immediately and waits up to two seconds for confirmation. Use a unique, exact, case-sensitive title. Missing and duplicate titles fail. A window manager can deny activation. Native Wayland sessions are unsupported.

For a Rust app, enable `["sync", "window"]`. The async client and embedded simulator also provide `play_guarded`. Window lookup and activation are synchronous.

```rust
use f_gamepad_sim::{Window, blocking::Client};

fn main() -> anyhow::Result<()> {
    let game = Window::find("My Game")?;
    game.focus()?;
    game.wait_for_focus()?;
    Client::new().play_guarded(&game, "3,A")?.wait()?;
    Ok(())
}
```

The worker checks keyboard focus before each guarded tick, including the first tick after queueing. Focus on a child of the selected window counts. On a mismatch or query error it releases scripted input and cancels that job. Other jobs stay queued. Ordinary `play` has no guard.

**Input remains system-wide.** Focus can change between the check and event delivery. Mouse clicks follow the pointer and games can read controllers in the background. Use a dedicated session when misplaced input would matter. Xvfb isolates window tests only. Linux uinput events still reach the host.

## Keyboard and mouse

`make run` creates a virtual keyboard and mouse alongside the gamepad by default. Any local process can send system-wide keystrokes and clicks through the API while the server runs. Physical keyboards and mice remain untouched.

Preview with `$pad preview examples/keyboard-mouse.tas`. For playback, focus the intended window before the first input. This example waits two seconds at 60 Hz before holding W and moving the mouse right for half a second.

```sh
printf '120\n30,KEY_W,MOVE(3,0)\n' | $pad run - --wait
```

Mix any of these controls with pad inputs on the same line. For example, `3,A,KEY_A,BTN_LEFT` holds both A controls and the left mouse button for three ticks.

| Input | Values |
| --- | --- |
| Keyboard | Linux evdev names from code 1 through 194, such as KEY_W, KEY_SPACE, KEY_LEFTSHIFT, KEY_ENTER and KEY_F12 |
| Mouse buttons | BTN_LEFT BTN_RIGHT BTN_MIDDLE BTN_SIDE BTN_EXTRA |
| Relative movement | `MOVE(dx,dy)` in integer counts per tick, positive right and down |
| Vertical scroll | `WHEEL(steps)` in integer steps per tick, positive up |

Movement and scrolling repeat every tick of the line. Pointer acceleration can affect the distance on screen.

## TAS scripts

Each nonempty line specifies a positive tick count followed by the entire scripted state for that duration. Use UTF-8, one line per state, case-insensitive names, and `#` for comments. This is a custom Xbox dialect inspired by CelesteTAS.

```text
1,A,B,X     # all three down on tick 0
2           # neutral on ticks 1 and 2
1,A         # A down again on tick 3
```

Omitted controls are released. Keep a button on consecutive lines to hold it. Leave at least one tick released between separate taps. Scripts play FIFO with one neutral scripted tick between jobs. The parser validates the whole script before queueing.

| Input | Values |
| --- | --- |
| Face and shoulder buttons | A B X Y LB RB |
| Stick clicks and system buttons | LSB RSB START BACK GUIDE |
| D-pad | U D L R, including diagonal pairs like `U,R` |
| Triggers | LT RT for full pressure, or `LT(0.3),RT(0.8)` from 0 to 1 |
| Sticks | `LS(x,y),RS(x,y)` from −1 to 1, positive right and up |

`--hz` accepts 1 through 1000. Timing uses absolute monotonic deadlines. The server rebases on overruns and preserves each scripted state. Linux scheduling and game polling are independent. At 120 Hz a one-tick tap lasts 8.33 ms and a 60 Hz game can miss it. Increase both press and release durations as needed.

## Physical input

By default the server exclusively grabs the first matching Xbox One S USB pad (045e:02ea) through evdev. It retries discovery every second when disconnected. With no pad, scripted input continues. Use `--no-merge` to leave the physical device alone. Applications may still list both pads or read hardware directly.

Buttons combine with OR, triggers use the higher pressure, and scripted D-pad directions take priority per axis. A specified stick replaces that physical stick, including explicit centering with `LS(0,0)`. Neutral scripted frames pass physical input through. A physically held A prevents a scripted release of A.

## Local API

The server binds only to `127.0.0.1:7878`. Any local process can submit or stop scripts without credentials.

```sh
curl -sS \
  -H 'Content-Type: application/json' \
  -d '{"name":"combo","script":"1,A,B,X\n2\n1,A"}' \
  http://127.0.0.1:7878/api/play
```

| Method | Path | Result |
| --- | --- | --- |
| POST | /api/play | Submit script text and optional name. Returns id, name, status, frames, tick and hz. |
| POST | /api/play-focused | Requires the window feature. Submit script, optional name, exact title and numeric X11 window ID in `window`. The server verifies the match and guards playback. |
| POST | /api/check | Same request, returns validated frame count without enqueueing. |
| GET | /api/status | Current job, ticks emitted, remaining seconds after this tick, queue length, physical connection, merged state, rate and overrun count. |
| GET | /api/queue | Pending jobs in order. |
| GET | /api/jobs/{id} | Job status (queued, running, completed or cancelled). |
| POST | /api/stop | Cancel all playback. No body required. |

Invalid scripts return HTTP 400 with a line number for malformed lines. The queue holds 128 waiting jobs (429 when full). The last 1024 finished jobs are retained in memory. Unknown or expired IDs return 404. Restarting the server clears all jobs.

Guarded clients use a separate endpoint so a server without window support returns 404. Plain play and check reject unknown fields. A router retained after worker shutdown rejects submissions with 503. Rust callers of the low-level engine now match `JobStatus::Queued`, `Running`, `Completed` or `Cancelled` instead of comparing strings. HTTP status values remain lowercase.

## Development

```sh
cargo test
cargo test --no-default-features
cargo test --all-features
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
```

The regular suite uses recording backends and ephemeral loopback servers. The all-features suite exercises both Rust clients against a shared worker. Two opt-in tests exercise the desktop and device interfaces.

```sh
# Create two real windows on an isolated X11 display with a recording backend.
xvfb-run -a cargo test --all-features --test playback focus_guard -- --ignored

# Stop existing simulators first. This emits a real system-wide gamepad A press.
cargo test --all-features --test uinput -- --ignored
```

The device test needs write access to `/dev/uinput` and read access to the new virtual gamepad event node. It verifies both press and release through evdev. No physical controller is required.
