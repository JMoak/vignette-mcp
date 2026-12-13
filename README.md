# Vignette

The stage for panes that stand outside an app's window.

When an agent sets things out in real frameless windows, something has to move those windows
together: open them at once, glide them in step with the display, keep them from drifting or
flickering. Vignette is that part, in Rust. Keywork-app, which builds Stead and Keywork, is its
first user.

Keywork's engine owns the words an agent uses (`show`, `arrange`, seats, moods, marks).
The app decides what each pane means and how its contents should look. Vignette can now
draw the app's instructions and move the resulting native window.

## What exists

- **`crates/panes-mover`** builds `kw-panes-mover`, a sidecar that moves its parent app's pane
  windows in one batch a frame. It touches only its parent's windows, changes their position, size,
  order and (since version 2 of its protocol) opacity, never shows, hides or focuses one, and has no
  file or network access. It can play a whole arrangement from one line: each window with its own
  frame, delay and duration. Version 2 plays a plan on springs (a new order keeps each window's
  speed), brings windows in and out with opacity, draws a scaled live picture of a window in a
  click-through window of its own for popping, unfolding and folding (the window itself takes over
  when the picture lands), and lays small moves (nudge, nod, shake, hop, lean, recoil, settle,
  breathe) over wherever a window is. Since 0.5.1 a plan can be marked `above`. Its windows and
  their pictures then stand above every other window while they travel, including a panel the app
  keeps always on top and the app the keeper is using. Each goes back to the top of the ordinary
  windows as it lands. On Windows 11 it also sets the colour of a window's edge, or
  takes the edge away, which is how the app draws a pane with no border at rest and an outline when
  a pane wants the keeper. [Its README](crates/panes-mover/README.md) has the protocol. It came from
  the `keywork-rust` repository on 2026-11-22 with its bench.
- **[`crates/pane-host`](crates/pane-host/README.md)** builds `kw-pane-host`, a Windows x64
  preview for one app-authored surface. It draws bounded rectangles and text, owns a
  non-activating window, and starts the mover for its arrival. The app can replace the
  picture without recreating the window. Protocol 2 optionally reports which region was
  pressed on which picture, without taking the keyboard. Protocol 3 adds wheel
  navigation and native playback of app-authored sprite frames. Reduced motion reveals
  a still picture in its final position. Closing the pane or the pipe ends the host.
- **`crates/input-helper`** builds `kw-input-helper`, the program the app starts while a remote
  keeper controls this machine: it turns their pointer and keys, sent under a live grant, into
  real input, and tells the app when someone here uses the machine so control can pause. Windows,
  Linux (X11) and macOS. [Its README](crates/input-helper/README.md) has the protocol and what
  it may do.
- **`vignette demo`** (`crates/core`, `crates/host`, `crates/vignette`) is a demo and test double:
  it opens up to sixteen panes natively, arranges them three ways and reports timings.
- **`probes/`**: `dwm_probe.rs` (built as an example of `panes-mover`) settled on 4 December 2026
  that a helper can draw live, scaled pictures of an Electron app's pane windows while the app keeps
  them at opacity 0, and hand over to the window itself without a flicker; `x11_probe.py` is the
  earlier X11 probe.

Keywork-app plays version 2 from its release that pins Vignette 0.5.0: it starts the mover with
`--protocol=2` and starts it again as version 1 when a mover does not know it. From 0.5.1 a version 2
mover writes `knows above` on the line after its greeting. The greeting itself is unchanged, so an
app that knows only 0.5.0 still recognises it.

Not built yet: restacking through the mover from the app, the mover on Linux (X11), and the input
helper on Wayland.

From 0.6.0 the release workflow publishes `kw-pane-host-windows-x64.exe` and
`kw-panes-mover-windows-x64.exe` together with `kw-input-helper` for Windows x64, Linux x64,
Linux arm64 and macOS arm64. All three packages must match the tag. Each binary has a
`.sha256` alongside it and a line in `SHA256SUMS`. The six files are unsigned. The mover
still works independently for existing clients.

## Measured

The mover, against Electron 45 on Windows 11, a 60 Hz display at 200% scale, 20 November 2026,
sixteen windows gliding together (full method and limits in `bench/` and the crate's tests):

| | Moved from JavaScript | Moved by the mover in one batch |
|---|---|---|
| Frames in which all sixteen windows landed in the same refresh | 253 of 559 (45%) | 388 of 388 |
| Load on the app's main process during a glide | about 80% of a core | about 15% |

A busy main thread still stalls every way alike: holding it for 100 ms delayed a window by about
110 ms whichever way it was moved.

The same comparison in the real app, with Keywork-app's own harness (`perf:panes-outside`), one
run each on 22 November 2026 with the mover built from this repository:

| | Moved from JavaScript | Moved by the mover |
|---|---|---|
| Frames in which all sixteen panes moved inside one refresh | 20 of 60 (33%) | 52 of 52 |
| First pane to last within a frame | 10.8 ms in the median frame | 0.1 ms |
| Load on the app's main process during the glide | 89% of a core | 18%, plus 5% in the mover |

The native demo, one run on 2026-11-21 on the same machine (release build):

| What | Result |
|---|---|
| First pane on screen | 27 ms after the program started |
| Twelve panes on screen | 55 ms after the program started |
| Twelve panes re-arranged (move and resize) | 36 frames, none late |

These are single-machine runs at one refresh rate; no frames were captured from the display itself.

## Try it

```powershell
cargo build --release
target\release\vignette.exe demo 12 playful --hold 1500
```

## Licence

MIT.
