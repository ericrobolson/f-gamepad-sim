# f-gamepad-sim

Script a virtual Xbox controller, keyboard and mouse on Linux using Rust and uinput. The server owns the controller and plays queued scripts on a dedicated thread. Input is system-wide. Start the server before opening a game and select the virtual controller in its settings.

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
| POST | /api/check | Same request, returns validated frame count without enqueueing. |
| GET | /api/status | Current job, ticks emitted, remaining seconds after this tick, queue length, physical connection, merged state, rate and overrun count. |
| GET | /api/queue | Pending jobs in order. |
| GET | /api/jobs/{id} | Job status (queued, running, completed or cancelled). |
| POST | /api/stop | Cancel all playback. No body required. |

Invalid scripts return HTTP 400 with a line number for malformed lines. The queue holds 128 waiting jobs (429 when full). The last 1024 finished jobs are retained in memory. Unknown or expired IDs return 404. Restarting the server clears all jobs.

## Development

`cargo test` runs the suite once. `make test` uses `cargo watch -x test` for continuous testing (install with `cargo install cargo-watch`). Run `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` before sharing changes.

Tests use the Clock, Input and Output traits to simulate scheduling, disconnects and controller states. API tests run on an ephemeral loopback port. No test requires a controller or uinput access.
