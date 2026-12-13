# Native pane preview

`kw-pane-host` is a Windows x64 preview for an application that owns a complete picture. It
has one non-activating pop-up window. The app supplies layout, colors, artwork, text and
meaning. The host draws with GDI and starts the adjacent mover for the arrival. The mover
can still move only its parent's windows. No app-supplied native window IDs or file paths
cross the scene protocol. The host has no agent tools or network calls.

## Build a pair

From the repository root with Rust 1.100, run

```powershell
cargo test --locked -p pane-host -p panes-mover
cargo build --locked --release -p pane-host -p panes-mover
./probes/pane-host/protocol.ps1
```

Keep the pair together. A host named `kw-pane-host-windows-x64.exe` looks for
`kw-panes-mover-windows-x64.exe`. In an installed app, use `kw-pane-host.exe` and
`kw-panes-mover.exe`. Verify the hashes of both binaries from the same pinned release
before launching the host. Preserve the existing renderer as a fallback if unavailable.

For a local app rehearsal, `$bundle = ./probes/pane-host/bundle.ps1` builds both programs
from this checkout and packs the installed names and `SHA256SUMS` into a local ZIP.
Pass `$bundle.ManifestSHA256` to the test client separately. Published releases provide
individual files instead. The ZIP is a local test artifact.

## Protocol 1

Start the host with `--protocol=1` and piped standard input and output. Wait for `ready 1`
and then send a line `frame <generation> <byte-count>\n` followed by exactly that many
UTF-8 bytes. Wait for the reply before sending another picture. The header allows up to
64 bytes including LF. Generation is a positive, increasing unsigned 64-bit integer.
Each body may use up to 262144 bytes and 8192 commands.

```text
scene-v1 560 360
fill 0 0 560 360 #1a1b26
text 20 12 440 32 #c0caf5 18 600 Native preview
text 535 4 24 28 #c0caf5 18 400 ×
```

Each command begins with its type, left, top, width, height and six-digit RGB color,
separated by single spaces. First paint the whole surface with a `fill`. A `text` command
adds a size from 10 to 36, weight 400 or 600 and a single-line label of up to 512 bytes.
Coordinates and sizes are integers in logical pixels. The preview draws at 2× and seats the
window at physical (96, 48). The client draws a close mark in the upper right. A release
inside the reserved 36 × 36 logical pixels at (524, 0) dismisses the window.

* The first accepted picture is painted at zero opacity before motion. A `facts ...`
  line reports mover counters before the first `presented <generation>`.
* `presented` follows client bitmap readback. This checks the native window's drawing
  code, not a physical monitor. It cannot establish that a person saw no blank frame.
* `rejected <generation> stale|invalid` retains the previous picture. Malformed framing,
  missing mover or native failures terminate the preview. A client must handle lost pipes.
* EOF, a native close or the close corner ends the session. The host replies
  `closed <last-presented-generation>`, using 0 if nothing was confirmed. With no updates
  the host blocks on a Windows event and the message queue. There is no lifetime timer.

Protocol 1 is read-only aside from dismissal. It rejects any frame containing a hit region.

## Protocol 2

Launch with `--protocol=2` and wait for `ready 2`. To respect a reduced-motion preference
at startup, append `--reduced-motion`. This creates the transparent window at its final
position. The host still verifies the first paint before asking the mover to reveal it
in place with zero fade duration. No spring, lift, or focus change is involved.

The app can choose a position and size in physical screen pixels at launch. The optional
`--bounds=x,y,width,height` goes last. Coordinates are signed integers within ±1,000,000.
Width and height are 14 × n and 9 × n, where n is a whole number from 40 through 80.
Without bounds the seat is (96, 48) at 1120 × 720. For example, this places a 714 × 459
window partly on a display left of the primary display.

```powershell
target/release/kw-pane-host.exe --protocol=2 --reduced-motion --bounds=-30,17,714,459
```

The app chooses the display and work area. Scene coordinates stay at 560 × 360. The
host paints directly into a bitmap at the target physical size. It rounds each logical
edge up to the first physical pixel assigned to that cell, and maps physical clicks
back by rounding down. Position and size stay fixed after arrival for the session.

The existing frame format, limits, drawing commands and acknowledgments still apply.
After the background fill, a scene can interleave drawing commands with up to 64 regions.
Each `hit <left> <top> <width> <height> <token>` counts toward the command limit and paints
nothing. For example, this scene gives the whole highlighted band a single target.

```text
scene-v1 560 360
fill 0 0 560 360 #1a1b26
fill 14 61 532 90 #25283c
text 24 85 400 28 #c0caf5 18 600 Open the result
hit 14 61 532 90 7
```

* Rectangles have positive width and height, use logical pixels, include their left and
  top edges, and exclude their right and bottom edges. They must fit entirely on the
  surface and cannot overlap each other or the reserved close corner.
* Tokens are distinct decimal integers from 1 through 64 within a picture. Leading
  zeroes, signs and extra arguments are invalid. Any error rejects the entire frame.
* A hand and a quiet highlight follow the pointer across targets. Holding a press
  strengthens the highlight. Its tone follows the artwork underneath. The host
  restores the original pixels on leave, cancellation or replacement of the scene.
  This feedback consumes no wire traffic and uses no timers.
* After `presented 12` for the example, a left
  press and release in that region reports `pressed 12 7`. It never activates the pane.
  Replacing the frame clears a held press. Leaving the target or releasing elsewhere
  cancels it. Events from before presentation, including the ambiguous system clock
  tick of presentation, cannot start a press.
* A press is a request to the app. Resolve it against the exact generation in this
  session. Discard it if the picture or the target has changed. Check the live item
  again before opening anything. Keep approvals, keyboard focus, accessible controls
  and all grant decisions in the app. A local window message cannot prove user intent.

The Windows probe runs the built host and mover at default and fractional scale
in both motion modes on private desktops.
It posts synthetic messages directly to the test child's pane. It does not inject machine
input, activate a desktop or read user activity. It checks hit edges, cancellation,
repaint, stale and invalid frames, the retained target, dismissal and exit.
Pass `-Folder` to check a locally built pair in a different directory. Live resizing,
screen-reader semantics and other operating systems still need separate work.

## Protocol 3

Launch with `--protocol=3` and wait for `ready 3`. Placement, optional reduced motion,
the `scene-v1` header, byte and command limits, feedback and reply format all follow
protocol 2. Two new commands may occur after the background fill. Versions 1 and 2
reject them. The following example alternates a pair of pixels and makes wheel
movement request the same actions as two buttons.

```text
scene-v1 560 360
fill 0 0 560 360 #202136
sprite 36 50 2 1 80 240,360 #bbbbdd,#5588ff ABBA
text 20 300 100 36 #bbbbdd 16 600 Previous
hit 20 300 100 36 4
text 140 300 100 36 #bbbbdd 16 600 Next
hit 140 300 100 36 5
wheel 4 5
```

### Sprite playback

`sprite <left> <top> <width> <height> <phase> <durations> <palette> <pixels>`

* A scene may contain up to three opaque sprites. Each fits in 84 × 80 logical
  pixels and may overlap a hit region. No two sprites may overlap. Keep the
  reserved close corner clear. Ordinary fill and text paint first, then sprites,
  then pointer feedback.
* Phase is an initial offset from 0 through 65535 milliseconds. Durations are a
  comma-separated sequence of one to twelve frame lengths, each 60 through 5000
  milliseconds. The host uses elapsed monotonic time since readiness plus phase,
  modulo the sum of the durations. Replacing a picture keeps the clock running.
* Palette is a comma-separated sequence of 1–64 colors in `#rrggbb` form.
  Each character in the last field is one palette index in this exact order
  `ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_`.
  Supply every pixel of each frame, left to right and top to bottom, with no
  separators or padding. Include the background pixels.
* A pose change repaints its area and any overlapping feedback without a new
  generation, acknowledgement or hit map. The host sleeps until the next pose,
  input or data from the app. Static pictures and identical frames need no timer.
  Reduced motion displays only the first frame, regardless of phase.

### Wheel navigation

A single optional `wheel <up> <down>` maps vertical scroll inside this pane to two
hit tokens in the same picture. Use 0 for a direction that cannot scroll. Emit only
navigation targets. The host validates token membership and knows nothing of the
actions behind those numbers. Keep decisions and tool execution in the app.

Unmodified wheel messages accumulate to a detent (120). One message can emit at
most one `pressed` report, even on a fast spin. The app may change the page after
each report. Partial deltas expire with that picture. A held click, modified
wheel or out-of-bounds message cannot page. Delivery to an inactive window depends
on Windows' setting for scrolling inactive windows. Keep explicit page controls
and the app's keyboard path available.

The private-desktop probe checks protocols 2 and 3 independently. It also covers
partial wheel deltas, disabled input, undeclared tokens, and a held press while
a sprite animates.

## Export test pictures

The separate example accepts scenes through protocol 3 and paints without opening a window or
invoking the mover. Hit regions have no pixels.
Give it pairs of plain scene files (no frame header) and new output paths. It writes top-down
1120 × 720, 32-bit BMPs. The host itself does not accept an export command.
Use `--at-ms=250` before the first path to sample a pose at that time. Otherwise
the exporter uses the first frame.

```powershell
cargo run --locked --release -p pane-host --example render-scene -- a.scene a.bmp b.scene b.bmp
```
