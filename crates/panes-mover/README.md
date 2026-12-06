# kw-panes-mover

A small Windows program an app starts to move, size, order, fade and show its own pane windows
together, in step with the display. It reads one command a line on standard input and writes one
event a line on standard output. It exits when its input closes or its parent process ends.

## What it may do

- It touches only top-level windows that belong to the process that started it. Any other window
  is refused by name.
- It changes a window's position, its size and what it stands under. It never shows, hides,
  activates or reframes a window, and never moves a window's owner.
- **Since version 2 it also changes a window's opacity**, with the same layered-window opacity the
  app itself sets (Electron's `setOpacity`). This is how it fades a window in and out. It does not
  show or hide windows: a window the app has hidden stays hidden whatever its opacity, and the app
  can always set the opacity back itself.
- **Since version 2 it has windows of its own**, in which the compositor draws live pictures of
  its parent's windows (DWM thumbnails) while they arrive scaled, fold away, swell or travel to a new
  size: one for windows that stand alone (the console) and one for windows another owns (its panes),
  so a picture overlaps the other windows as its window would. They have no surface, let the pointer
  through, never activate, are not in the taskbar, stand directly above the windows they picture,
  and are hidden whenever no picture is up. They are never focused.
- **Since 0.5.1, a plan marked `above`** puts its windows among the windows kept always on top for
  as long as they travel, and each back at the top of the ordinary windows as it lands (below). It
  never leaves one there: not when the plan is cut short, retargeted or stopped.
- It has no file or network access, and it costs nothing while nothing is moving.

`glide` changes position only. Size and order change only through `play`, `plan` and `stack`;
opacity only through `plan` and `release`.

## Starting

`kw-panes-mover [--issue=defer|async] [--protocol=2]`. It greets with `ready 1 <parent pid>`, or
with `--protocol=2` with `ready 2 <parent pid> scaled`. Every version 1 line means the same under
either greeting. Lines are at most 4096 bytes, 8192 under `--protocol=2`.

Under `--protocol=2` a second line follows the greeting at once, before any command is read:
`knows above`. It lists, one word each, what the mover can do beyond 0.5.0, and later versions may
add words, so read it as a list. The greeting line itself does not change, because an app may
compare it exactly. 0.5.0 writes no such line.

## Commands

Numbers are whole and in physical pixels. A window is its handle in hexadecimal. Percentages are
whole: bounce `15` is 0.15.

| Command | What it does |
|---|---|
| `glide <id> <ms> <window>@<x>,<y>><x>,<y> ...` | Moves up to 64 windows from where their owner says they are to where they go, all setting off now and taking `<ms>`. |
| `play <id> <part> ...` | Plays up to 32 windows, each with its own frame, delay and duration. A part is `<window>@<x>,<y>,<w>,<h>><x>,<y>,<w>,<h>`, then optionally `+<delay ms>`, then optionally `~<duration ms>`, then optionally `!`. A window waits untouched until its delay has passed. Its size grows along the way, or with `!` changes at once as it sets off. A part whose size does not change never sizes its window. |
| `plan <id> [above] <part> ...` | Version 2. Up to 32 windows on springs, with arrivals, leavings and fades (below). With `above` (since 0.5.1), the windows and their pictures stand above every other window while they travel (below). |
| `gesture <id> <window>:<name>[:<x>,<y>][*<strength %>][+<delay ms>] ...` | Version 2. Up to 64 small moves laid over wherever each window is (below). |
| `stack <base> <window> ...` | Orders up to 64 windows from the bottom up, directly above `<base>` and under whatever already stood above it. Done before the next command is read. |
| `release <window>` | Stops moving a window and leaves it where it is. A window a plan or gesture holds also has its fade finished at the value it was going to, any picture taken away and the real window left showing as its part meant. |
| `border <window> <rrggbb>`, `border <window> none` or `border <window> clear` | Colours a window's frame, draws no frame at all, or gives the frame back the colour the system chooses (Windows 11; `none` since 0.3.0). Before Windows 11 it is refused with `border-failed`, and the window keeps the frame it has. |
| `stats` | Reports the frames issued since the last report. Its answer comes after every command before it has been taken up, so the pair is a round trip. |
| `facts` | Version 2. What the mover and the compositor did since the last `facts` (below). |
| `painted <window> <width>,<height>` | Version 2. The window's page has drawn itself at this client size (pixels), the latest word counting: a picture waiting to grow over it goes on, a plan waiting for it sets off (below). Said each time the page draws itself at a new size while the mover sizes its window. No answer. |
| `trace on` / `trace off` | Version 2. One `frame` event for every frame that changes something, while on. |

A newer `glide`, `play` or `plan` takes a window out of an older one and carries on from where that
one had brought it, including a size it was part-way through. A `plan` also keeps the speed a window
has: its springs start from the window's position and velocity.

The first position (and size) in a target or part is what the app believes about the window.
The mover measures the difference from the window's real frame once and keeps it, so a window
whose app leaves out a border still lands where the app means.

### A plan's part

`<window>@<x>,<y>,<w>,<h>><x>,<y>,<w>,<h>` then fields, each `;<key>=<value>`, each at most once:

| Field | Meaning |
|---|---|
| `after=<ms>` | Sets off this long after the plan is read. Until then a moving window keeps moving; an arriving one is left untouched. |
| `spring=<ms>[,<bounce %>]` | Position and size travel on a spring per value, described by how long it feels and how much it bounces (0 to 90; 0 is critically damped). Worked out in closed form from the moment it set off, so the same time always gives the same place. Without it, the window jumps. |
| `size=now` | Takes its new size on its first frame, then only travels. |
| `fade=<opacity %>,<ms>` | Opacity goes in a straight line to that value over that time. |
| `via=<x>,<y>,<w>,<h>,<then ms>[,<finish ms>]` | A stop on the way: it travels to that frame first, and that long after setting off goes on to the part's second rect with the speed it has, on the part's spring or one of `finish ms`. Not with `arrive` or `leave`. |
| `arrive=glide,<x>,<y>,<w>,<h>[,<fade ms>]` | Starts at that frame and springs to its seat, fading in if a fade is given. |
| `arrive=lift,<px>,<fade ms>` | Starts `px` below its seat, fades in and springs up into it. |
| `arrive=pop,<scale %>,<fade ms>,<bounce %>` | A picture of it appears at that scale in its seat and springs to full size; then the window itself takes over. |
| `arrive=unfold,<x>,<y>,<w>,<h>,<fade ms>,<bounce %>` | A picture of it starts inside that rect and springs out to its seat; then the window itself takes over. |
| `leave=glide,<fade ms>` and `leave=sink,<fade ms>` | It springs to the part's second rect while fading to nothing. |
| `leave=fold,<fade ms>` | A picture replaces it and shrinks into the part's second rect, fading from 45% of its spring. |

A window already showing whose size a part changes travels as a picture of itself, and so does
every window of the same `plan` line that only moves (unless `size=now` is given). The picture is
put exactly over the window and the window hidden under it, on the frame the part sets off. The
picture shows the window's page at its own size from its top left corner, never stretched and never
beyond what the page has drawn, within a frame that moves on the part's springs, because a page takes
a few frames to draw itself after its window is resized and until then shows what it showed before.
A window with a title bar of its own (the console) keeps its title bar in its picture.

The hidden window is sized along with that frame, a frame at a time, so its page lays itself out
again as the frame changes, a little behind it, as a page does while its window is resized by hand,
and nothing lays itself out once the window is real again:

- Where it shrinks, it is never made smaller than the frame (the page is only cut off by it), and it
  takes its final size once the frame is within 3 pixels of it.
- Where it grows, it is sized 50 ms of travel ahead of the frame, and the frame grows that way only
  once the page has drawn itself larger (the app says so with `painted`; without word the mover goes
  on after 300 ms).
- A `plan` line that makes a window larger, and smaller in no direction, waits until that window's
  page has drawn itself at its first larger size (at most 150 ms) before any of its parts sets off,
  and every part, small moves for its windows included, keeps its timing from then. The window then
  moves and grows on the same frame instead of setting off and growing later.

The hidden window rides under its picture, so the pointer lands on what is seen. At rest it comes
back under its picture as after an arrival, once its page has drawn itself at its final size. A
window being moved or sized by hand is left out of a plan. A host draws its pictures in the order they
were made, so a picture made for a window that stands under windows already pictured is put under
theirs. A host stands in the same band as the windows it pictures (among the windows kept always on
top when they are, an owner counting for its owned windows), both hosts are put back above their
windows after a `stack`, and the host for windows that stand alone never stands over the host for
the windows they own.

For an arrival the app shows the window inactive at opacity 0 and then sends the plan. A plan with an arrival waits, at most 150 ms, until each arriving window's page has said it drew itself (`painted`, sent by the app two frames after it shows the window), so no window is seen before its page has drawn; every part keeps its timing from then. A picture
lies exactly on the window's client area; when it has landed, the window's own opacity comes up
under it over 50 ms (bringing its shadow and rounded corners, which a picture lacks), then the
picture fades over 50 ms. A leaving ends with the window at opacity 0, where it is; the app hides
it on `settled`. If a picture cannot be made, the style is played in place (pop and unfold as a
lift of 22 app units, fold as a sink toward its rect) and the event `in-place` says so.

### A plan marked above

`plan <id> above <part> ...`: the word comes directly after the id and marks every window of the
line. It is for an act that comes out of a window the app keeps always on top (a small panel, a
companion), or that the keeper asks for while another app is in front. An act that spans several
lines marks each of them. 0.5.0 refuses the whole line (`refused - bad-window`), so an app sends the
word only to a mover that has said `knows above`.

- As the line is read, before the next one, its windows are put at the top of the windows kept
  always on top, one at a time from the lowest, so they keep their order among themselves.
  Windows the mover refuses and a window the keeper is dragging are left alone.
- The hosts go back directly above the highest window they picture, which now puts them in that
  band too. The act's pictures are drawn above the panel and above other apps' windows.
- As each window lands, it goes to the top of the ordinary windows, under every window kept on top.
  A window lands when its part ends: at rest, its picture handed over, its fade done. If windows
  of its act that stood above it are already back, it goes directly under the lowest of them, so
  the act keeps its order whatever order its windows land in. A window already kept on top before
  the act stays on top. When the last window is back, the hosts return to where they stand for an
  unmarked plan.
- `release`, a `glide` or `play` that takes the window, and the mover's input closing each count
  as landing, and the window goes back at once. A newer `plan` line keeps a raised window raised
  until it lands under that line.
- Every call is `SetWindowPos` with `SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER`.
  Nothing is activated, the focus does not change, and no owner moves. Windows moves a window's
  owned windows into and out of the band with it.
- An unmarked plan changes no band. While a marked act runs, a host that also pictures an unmarked
  act's windows draws those above too.

### Small moves

`nudge` (two pushes of 10, toward the point if given), `nod` (a dip of 9), `shake` (three of 8),
`hop` (16 up, then 5), `lean` (12 toward the point), `recoil` (6 away from the point), `settle` (a
picture of the window swells 2% and eases back) and `breathe` (a picture swells 1.2%, three times in
3.6 s). Sizes are in app units, scaled by the window's display scale and the strength. A move rides
on top of a spring and leaves the window exactly where the spring puts it; a new move replaces the
old, whose remainder dies away in about 120 ms. While a picture swells over a window, the window
stays showing and keeps the pointer.

## Events

| Event | When |
|---|---|
| `ready 1 <parent pid>` or `ready 2 <parent pid> scaled` | Once, at start. |
| `knows above` | Under version 2, on the line after the greeting (since 0.5.1): what it can do beyond 0.5.0. |
| `settled <id>` | Every window of that glide, play, plan or gesture has landed, been released or been taken by a newer one. |
| `refused <window> <reason>` | That window was left out of a command. The rest of the command goes ahead. |
| `refused - <reason>` | A line could not be read. Nothing was done. |
| `in-place <window> no-host` or `in-place <window> no-picture:<hresult>` | A scaled style was played in place. |
| `stats frames=<n> missed=<n> mean_us=<n> worst_us=<n>` | The answer to `stats`. |
| `facts frames=<n> late=<n> worst_gap_us=<n> mean_issue_us=<n> worst_issue_us=<n> pictures=<n> refreshes=<n> composed=<n or ->` | The answer to `facts`: frames that changed something, refreshes slept through, the longest wait between frames, the time spent issuing, picture updates, refreshes spanned, and the compositor's own frame counter over the span (`DwmGetCompositionTimingInfo`; on Windows 11 build 26300 it moves only with the caller's own changes, so treat it as a rough check). |
| `frame <qpc µs> gap=<µs> issue=<µs> windows=<n> pictures=<n> late=<n> composed=<n or ->` | One per frame while tracing, followed by ` drawn=<window>:<x>,<y>,<w>,<h>,<opacity>;...` for the pictures it drew and ` gone=<window>,...` for those it took away, when there are any. The time is the performance counter, the clock Windows.Graphics.Capture stamps frames with. |

## What sizing costs

Windows sizes a window while the call waits, so a frame that sizes many windows takes longer than
a frame that only moves them. Measured in Keywork-app on 22 November 2026 (60 Hz, sixteen real
panes, one run each): moving only, or sizing at once, 62 updates a second; growing on the way,
62 with four panes, 56 with eight and 30 with sixteen. In every case all the panes of a frame
changed inside one refresh. The app chooses `!` (or `size=now`) when many panes change size at once.
Since version 2 can draw pictures, a `plan` sizes each window once, unseen, and the size travels as
its picture (above).

## Pictures, measured

The probe of 4 December 2026 (`probes/dwm_probe.rs`; Electron 45, Windows 11 build 26300, 60 Hz at
200%): a helper cannot cloak its parent's windows (access denied), but a DWM thumbnail of a window
at opacity 0 renders at full opacity and stays live, in step with the page (0 frames behind),
without any change to Electron's occlusion tracking or throttling. Twelve pictures rescaled every
refresh: 181 frames, none late, 0.4 ms of calls a frame. Picture to window on one refresh: no
flicker, no movement at 200%; only the window's shadow and rounded corners differ, hence the soft
handover.

The mover itself, the same day, twelve windows: pop ripple 40 frames and unfold ripple 52, none
late; fold and sink of all twelve, none late; six windows resizing on every frame through a second
order 70 ms after the first, 1 late of 48 (12.6 ms to issue the worst frame).

## How it keeps windows together

Each refresh it waits for the compositor, works out where every moving window should be and issues
all of them as one batch, then the pictures, then the opacities. `glide` and `play` ease with the
app's fifth-power curve; `plan` and `gesture` use springs and the study's curves. Delays and
durations are counted on the mover's clock, so a staggered arrangement does not depend on the app's
timers.
