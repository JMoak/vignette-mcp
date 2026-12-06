use std::fmt;
use std::ops::RangeInclusive;
use std::str::{FromStr, SplitAsciiWhitespace};

use crate::moves::Name;
use crate::screen::{Point, Rect, Size, Window};

pub const VERSION: u32 = 1;
pub const VERSION_TWO: u32 = 2;
pub const MAX_LINE_BYTES: usize = 4096;
// A plan of 32 windows with arrivals needs more than version 1 allows; started for version 2,
// the mover reads longer lines.
pub const MAX_LINE_BYTES_TWO: usize = 8192;
pub const MAX_PLAN_WINDOWS: usize = 32;
pub const MAX_GESTURE_WINDOWS: usize = 64;
pub const MOST_BOUNCE_PERCENT: u32 = 90;
pub const MOST_SCALE_PERCENT: u32 = 400;
pub const MAX_WINDOWS: usize = 64;
// A part is longer than a glide's target, and the largest play still has to fit in one line.
pub const MAX_PLAY_WINDOWS: usize = 32;
pub const MAX_COORDINATE: i32 = 1_000_000;
pub const MAX_SIDE: i32 = 100_000;
/// What a version 2 mover can do beyond 0.5.0, said on the line after its greeting (`knows ...`):
/// an app that compares the greeting line exactly still knows it, and one that does not read the
/// line passes over it.
pub const KNOWN_WORDS: &[&str] = &[ABOVE];
/// The mark of a plan whose windows, and their pictures, stand above every other window while
/// they travel (since 0.5.1).
pub const ABOVE: &str = "above";

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Glide { id: u32, duration_ms: u32, targets: Vec<Target> },
    Play { id: u32, parts: Vec<Part> },
    Stack { base: Window, windows: Vec<Window> },
    Release { window: Window },
    Border { window: Window, paint: Paint },
    Stats,
    Plan { id: u32, above: bool, parts: Vec<PlanPart> },
    Gesture { id: u32, moves: Vec<Move> },
    Facts,
    Trace(bool),
    Painted { window: Window, size: Size },
}

/// One window's part in a plan (version 2): where its owner says it stands, where it ends at its
/// real size, when it sets off, the spring it travels on, and what happens to its showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlanPart {
    pub window: Window,
    pub at: Rect,
    pub to: Rect,
    pub after_ms: u32,
    pub travel: Travel,
    pub size_now: bool,
    pub showing: Showing,
    pub via: Option<Via>,
}

/// A stop on the way: the window travels to `rect` first, and `then_ms` after setting off goes on
/// to its part's second rect from where it is and as fast as it is going, on the part's spring or
/// one of `finish_ms`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Via {
    pub rect: Rect,
    pub then_ms: u32,
    pub finish_ms: Option<u32>,
}

/// A spring as a duration and a bounce in whole percent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Travel {
    pub duration_ms: u32,
    pub bounce_percent: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Showing {
    Kept,
    Fade { opacity_percent: u32, duration_ms: u32 },
    Arrive(Arrival),
    Leave(Leaving),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arrival {
    Glide { from: Rect, fade_ms: u32 },
    Lift { by: i32, fade_ms: u32 },
    Pop { scale_percent: u32, fade_ms: u32, bounce_percent: u32 },
    Unfold { from: Rect, fade_ms: u32, bounce_percent: u32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leaving {
    Glide { fade_ms: u32 },
    Sink { fade_ms: u32 },
    Fold { fade_ms: u32 },
}

/// One small move: which window, which move, the point it refers to, how strong, and when.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Move {
    pub window: Window,
    pub name: Name,
    pub toward: Option<Point>,
    pub strength_percent: u32,
    pub after_ms: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    pub window: Window,
    pub at: Point,
    pub to: Point,
}

/// One window's part in a play: where its owner says it stands, where it goes, how long after
/// the play starts it sets off, how long it takes, and whether it takes its new size at once as
/// it sets off instead of growing into it on the way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Part {
    pub window: Window,
    pub at: Rect,
    pub to: Rect,
    pub delay_ms: u32,
    pub duration_ms: u32,
    pub size_at_once: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
}

/// What a window's frame is drawn in: a colour, the colour the system would give it, or nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paint {
    Colour(Rgb),
    System,
    Nothing,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    Ready { parent_pid: u32 },
    ReadyTwo { parent_pid: u32, scaled: bool },
    Knows,
    Settled { id: u32 },
    Refused { window: Option<Window>, reason: Reason },
    Stats(Report),
    InPlace { window: Window, reason: Fallback },
    Facts(Facts),
    Frame(FrameFacts),
}

/// Why a scaled style was played in place for a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fallback {
    NoHost,
    NoPicture(i32),
}

/// What the mover and the compositor did since the last `facts`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Facts {
    pub frames: u64,
    pub late: u64,
    pub worst_gap_us: u64,
    pub mean_issue_us: u64,
    pub worst_issue_us: u64,
    pub pictures: u64,
    pub composed: Option<u64>,
    pub refreshes: u64,
}

/// One issued frame, while tracing: its timing, and every picture it drew (where, how opaque) or
/// took away.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct FrameFacts {
    pub qpc_us: u64,
    pub gap_us: u64,
    pub issue_us: u64,
    pub windows: u32,
    pub pictures: u32,
    pub late: u64,
    pub composed: Option<u64>,
    pub drawn: Vec<(Window, Rect, u8)>,
    pub gone: Vec<Window>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Report {
    pub frames: u64,
    pub missed: u64,
    pub mean_us: u64,
    pub worst_us: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    UnknownCommand,
    MissingArgument,
    UnexpectedArgument,
    BadId,
    BadDuration,
    BadWindow,
    BadPoint,
    BadRect,
    BadDelay,
    BadColour,
    TooManyWindows,
    DuplicateWindow,
    LineTooLong,
    NotText,
    NoSuchWindow,
    NotParentWindow,
    NotTopLevel,
    BorderFailed(i32),
    BadField,
    BadStyle,
    BadGesture,
    BadPercent,
}

pub fn parse(line: &str) -> Result<Option<Command>, Reason> {
    let mut words = line.split_ascii_whitespace();
    let Some(verb) = words.next() else {
        return Ok(None);
    };
    let command = match verb {
        "glide" => glide(&mut words)?,
        "play" => play(&mut words)?,
        "stack" => stack(&mut words)?,
        "release" => Command::Release { window: window(next(&mut words)?)? },
        "border" => border(&mut words)?,
        "stats" => Command::Stats,
        "plan" => plan(&mut words)?,
        "gesture" => gesture(&mut words)?,
        "facts" => Command::Facts,
        "painted" => Command::Painted { window: window(next(&mut words)?)?, size: size(next(&mut words)?)? },
        "trace" => match next(&mut words)? {
            "on" => Command::Trace(true),
            "off" => Command::Trace(false),
            _ => return Err(Reason::UnexpectedArgument),
        },
        _ => return Err(Reason::UnknownCommand),
    };
    match words.next() {
        Some(_) => Err(Reason::UnexpectedArgument),
        None => Ok(Some(command)),
    }
}

impl fmt::Display for Event {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Event::Ready { parent_pid } => write!(out, "ready {VERSION} {parent_pid}"),
            Event::ReadyTwo { parent_pid, scaled } => {
                let route = if *scaled { "scaled" } else { "in-place" };
                write!(out, "ready {VERSION_TWO} {parent_pid} {route}")
            }
            Event::Knows => write!(out, "knows {}", KNOWN_WORDS.join(" ")),
            Event::Settled { id } => write!(out, "settled {id}"),
            Event::Refused { window: Some(window), reason } => write!(out, "refused {window} {reason}"),
            Event::Refused { window: None, reason } => write!(out, "refused - {reason}"),
            Event::Stats(report) => write!(out, "stats {report}"),
            Event::InPlace { window, reason: Fallback::NoHost } => write!(out, "in-place {window} no-host"),
            Event::InPlace { window, reason: Fallback::NoPicture(result) } => {
                write!(out, "in-place {window} no-picture:{result:08x}")
            }
            Event::Facts(facts) => write!(out, "facts {facts}"),
            Event::Frame(frame) => write!(out, "frame {frame}"),
        }
    }
}

impl fmt::Display for Facts {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Facts {
            frames,
            late,
            worst_gap_us,
            mean_issue_us,
            worst_issue_us,
            pictures,
            composed,
            refreshes,
        } = self;
        write!(
            out,
            "frames={frames} late={late} worst_gap_us={worst_gap_us} mean_issue_us={mean_issue_us} worst_issue_us={worst_issue_us} pictures={pictures} refreshes={refreshes} composed="
        )?;
        match composed {
            Some(composed) => write!(out, "{composed}"),
            None => out.write_str("-"),
        }
    }
}

impl fmt::Display for FrameFacts {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let FrameFacts { qpc_us, gap_us, issue_us, windows, pictures, late, composed, drawn, gone } = self;
        write!(
            out,
            "{qpc_us} gap={gap_us} issue={issue_us} windows={windows} pictures={pictures} late={late} composed="
        )?;
        match composed {
            Some(composed) => write!(out, "{composed}")?,
            None => out.write_str("-")?,
        }
        for (at, (window, Rect { origin, size }, opacity)) in drawn.iter().enumerate() {
            let lead = if at == 0 { " drawn=" } else { ";" };
            write!(out, "{lead}{window}:{},{},{},{},{opacity}", origin.x, origin.y, size.width, size.height)?;
        }
        for (at, window) in gone.iter().enumerate() {
            write!(out, "{}{window}", if at == 0 { " gone=" } else { "," })?;
        }
        Ok(())
    }
}

impl fmt::Display for Report {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Report { frames, missed, mean_us, worst_us } = self;
        write!(out, "frames={frames} missed={missed} mean_us={mean_us} worst_us={worst_us}")
    }
}

impl fmt::Display for Reason {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Reason::UnknownCommand => "unknown-command",
            Reason::MissingArgument => "missing-argument",
            Reason::UnexpectedArgument => "unexpected-argument",
            Reason::BadId => "bad-id",
            Reason::BadDuration => "bad-duration",
            Reason::BadWindow => "bad-window",
            Reason::BadPoint => "bad-point",
            Reason::BadRect => "bad-rect",
            Reason::BadDelay => "bad-delay",
            Reason::BadColour => "bad-colour",
            Reason::TooManyWindows => "too-many-windows",
            Reason::DuplicateWindow => "duplicate-window",
            Reason::LineTooLong => "line-too-long",
            Reason::NotText => "not-text",
            Reason::NoSuchWindow => "no-such-window",
            Reason::NotParentWindow => "not-parent-window",
            Reason::NotTopLevel => "not-top-level",
            Reason::BorderFailed(result) => return write!(out, "border-failed:{result:08x}"),
            Reason::BadField => "bad-field",
            Reason::BadStyle => "bad-style",
            Reason::BadGesture => "bad-gesture",
            Reason::BadPercent => "bad-percent",
        };
        out.write_str(text)
    }
}

type Words<'line> = SplitAsciiWhitespace<'line>;

fn glide(words: &mut Words) -> Result<Command, Reason> {
    let id = number(next(words)?).ok_or(Reason::BadId)?;
    let duration_ms = number(next(words)?).ok_or(Reason::BadDuration)?;
    let mut targets: Vec<Target> = Vec::new();
    for word in words {
        let target = target(word)?;
        if targets.len() == MAX_WINDOWS {
            return Err(Reason::TooManyWindows);
        }
        if targets.iter().any(|earlier| earlier.window == target.window) {
            return Err(Reason::DuplicateWindow);
        }
        targets.push(target);
    }
    if targets.is_empty() {
        return Err(Reason::MissingArgument);
    }
    Ok(Command::Glide { id, duration_ms, targets })
}

fn play(words: &mut Words) -> Result<Command, Reason> {
    let id = number(next(words)?).ok_or(Reason::BadId)?;
    let mut parts: Vec<Part> = Vec::new();
    for word in words {
        let part = part(word)?;
        if parts.len() == MAX_PLAY_WINDOWS {
            return Err(Reason::TooManyWindows);
        }
        if parts.iter().any(|earlier| earlier.window == part.window) {
            return Err(Reason::DuplicateWindow);
        }
        parts.push(part);
    }
    if parts.is_empty() {
        return Err(Reason::MissingArgument);
    }
    Ok(Command::Play { id, parts })
}

// plan <id> [above] <part> ...
fn plan(words: &mut Words) -> Result<Command, Reason> {
    let id = number(next(words)?).ok_or(Reason::BadId)?;
    let mut words = words.peekable();
    let above = words.next_if_eq(&ABOVE).is_some();
    let mut parts: Vec<PlanPart> = Vec::new();
    for word in words {
        let part = plan_part(word)?;
        if parts.len() == MAX_PLAN_WINDOWS {
            return Err(Reason::TooManyWindows);
        }
        if parts.iter().any(|earlier| earlier.window == part.window) {
            return Err(Reason::DuplicateWindow);
        }
        parts.push(part);
    }
    if parts.is_empty() {
        return Err(Reason::MissingArgument);
    }
    Ok(Command::Plan { id, above, parts })
}

// <window>@<x>,<y>,<w>,<h>><x>,<y>,<w>,<h>[;<field>]...
fn plan_part(word: &str) -> Result<PlanPart, Reason> {
    let mut fields = word.split(';');
    let journey = fields.next().ok_or(Reason::BadWindow)?;
    let (handle, journey) = journey.split_once('@').ok_or(Reason::BadWindow)?;
    let (at, to) = journey.split_once('>').ok_or(Reason::BadRect)?;
    let mut part = PlanPart {
        window: window(handle)?,
        at: rect(at)?,
        to: rect(to)?,
        after_ms: 0,
        travel: Travel::default(),
        size_now: false,
        showing: Showing::Kept,
        via: None,
    };
    let mut seen: Vec<&str> = Vec::new();
    for field in fields {
        let (key, value) = field.split_once('=').ok_or(Reason::BadField)?;
        let exclusive = matches!(key, "fade" | "arrive" | "leave");
        let clash = seen.contains(&key)
            || (exclusive && seen.iter().any(|earlier| matches!(*earlier, "fade" | "arrive" | "leave")));
        if clash {
            return Err(Reason::BadField);
        }
        seen.push(key);
        let values: Vec<&str> = value.split(',').collect();
        match key {
            "after" => part.after_ms = whole(value, Reason::BadDelay)?,
            "spring" => part.travel = travel(&values)?,
            "size" if value == "now" => part.size_now = true,
            "fade" => part.showing = fade(&values)?,
            "arrive" => part.showing = Showing::Arrive(arrival(&values)?),
            "leave" => part.showing = Showing::Leave(leaving(&values)?),
            "via" => part.via = Some(via(&values)?),
            _ => return Err(Reason::BadField),
        }
    }
    // A stop on the way is for a window already out; an arrival or a leaving has its own path.
    let travels_only = matches!(part.showing, Showing::Kept | Showing::Fade { .. });
    if part.via.is_some() && !travels_only {
        return Err(Reason::BadField);
    }
    Ok(part)
}

// <x>,<y>,<w>,<h>,<then ms>[,<finish spring ms>]
fn via(values: &[&str]) -> Result<Via, Reason> {
    let (rect_words, rest) = values.split_at_checked(4).ok_or(Reason::BadField)?;
    let [x, y, w, h] = rect_words else { return Err(Reason::BadField) };
    let rect = rect_of(x, y, w, h)?;
    match rest {
        [then] => Ok(Via { rect, then_ms: whole(then, Reason::BadDelay)?, finish_ms: None }),
        [then, finish] => Ok(Via {
            rect,
            then_ms: whole(then, Reason::BadDelay)?,
            finish_ms: Some(whole(finish, Reason::BadDuration)?),
        }),
        _ => Err(Reason::BadField),
    }
}

fn travel(values: &[&str]) -> Result<Travel, Reason> {
    match values {
        [duration] => Ok(Travel { duration_ms: whole(duration, Reason::BadDuration)?, bounce_percent: 0 }),
        [duration, bounce] => Ok(Travel {
            duration_ms: whole(duration, Reason::BadDuration)?,
            bounce_percent: bounce_of(bounce)?,
        }),
        _ => Err(Reason::BadField),
    }
}

fn fade(values: &[&str]) -> Result<Showing, Reason> {
    let [opacity, duration] = values else { return Err(Reason::BadField) };
    let opacity_percent = percent(opacity, 100)?;
    Ok(Showing::Fade { opacity_percent, duration_ms: whole(duration, Reason::BadDuration)? })
}

fn arrival(values: &[&str]) -> Result<Arrival, Reason> {
    let fade = |text: &str| whole(text, Reason::BadDuration);
    match values {
        ["glide", x, y, w, h] => Ok(Arrival::Glide { from: rect_of(x, y, w, h)?, fade_ms: 0 }),
        ["glide", x, y, w, h, fade_ms] => {
            Ok(Arrival::Glide { from: rect_of(x, y, w, h)?, fade_ms: fade(fade_ms)? })
        }
        ["lift", by, fade_ms] => Ok(Arrival::Lift { by: coordinate(by)?, fade_ms: fade(fade_ms)? }),
        ["pop", scale, fade_ms, bounce] => Ok(Arrival::Pop {
            scale_percent: percent(scale, MOST_SCALE_PERCENT).and_then(nonzero)?,
            fade_ms: fade(fade_ms)?,
            bounce_percent: bounce_of(bounce)?,
        }),
        ["unfold", x, y, w, h, fade_ms, bounce] => Ok(Arrival::Unfold {
            from: rect_of(x, y, w, h)?,
            fade_ms: fade(fade_ms)?,
            bounce_percent: bounce_of(bounce)?,
        }),
        [style, ..] if matches!(*style, "glide" | "lift" | "pop" | "unfold") => Err(Reason::BadField),
        _ => Err(Reason::BadStyle),
    }
}

fn leaving(values: &[&str]) -> Result<Leaving, Reason> {
    let fade = |text: &str| whole(text, Reason::BadDuration);
    match values {
        ["glide", fade_ms] => Ok(Leaving::Glide { fade_ms: fade(fade_ms)? }),
        ["sink", fade_ms] => Ok(Leaving::Sink { fade_ms: fade(fade_ms)? }),
        ["fold", fade_ms] => Ok(Leaving::Fold { fade_ms: fade(fade_ms)? }),
        [style, ..] if matches!(*style, "glide" | "sink" | "fold") => Err(Reason::BadField),
        _ => Err(Reason::BadStyle),
    }
}

fn gesture(words: &mut Words) -> Result<Command, Reason> {
    let id = number(next(words)?).ok_or(Reason::BadId)?;
    let mut moves: Vec<Move> = Vec::new();
    for word in words {
        let small = small_move(word)?;
        if moves.len() == MAX_GESTURE_WINDOWS {
            return Err(Reason::TooManyWindows);
        }
        if moves.iter().any(|earlier| earlier.window == small.window) {
            return Err(Reason::DuplicateWindow);
        }
        moves.push(small);
    }
    if moves.is_empty() {
        return Err(Reason::MissingArgument);
    }
    Ok(Command::Gesture { id, moves })
}

// <window>:<name>[:<x>,<y>][*<strength %>][+<delay ms>]
fn small_move(word: &str) -> Result<Move, Reason> {
    let (word, after_ms) = match word.split_once('+') {
        Some((rest, delay)) => (rest, whole(delay, Reason::BadDelay)?),
        None => (word, 0),
    };
    let (word, strength_percent) = match word.split_once('*') {
        Some((rest, strength)) => (rest, percent(strength, MOST_SCALE_PERCENT)?),
        None => (word, 100),
    };
    let mut pieces = word.split(':');
    let handle = window(pieces.next().ok_or(Reason::BadWindow)?)?;
    let name = pieces.next().and_then(Name::named).ok_or(Reason::BadGesture)?;
    let toward = pieces.next().map(point).transpose()?;
    if pieces.next().is_some() {
        return Err(Reason::BadGesture);
    }
    Ok(Move { window: handle, name, toward, strength_percent, after_ms })
}

fn rect_of(x: &str, y: &str, w: &str, h: &str) -> Result<Rect, Reason> {
    rect(&format!("{x},{y},{w},{h}"))
}

fn whole(text: &str, reason: Reason) -> Result<u32, Reason> {
    number(text).ok_or(reason)
}

fn percent(text: &str, most: u32) -> Result<u32, Reason> {
    number::<u32>(text).filter(|value| *value <= most).ok_or(Reason::BadPercent)
}

fn bounce_of(text: &str) -> Result<u32, Reason> {
    percent(text, MOST_BOUNCE_PERCENT)
}

fn nonzero(value: u32) -> Result<u32, Reason> {
    if value == 0 { Err(Reason::BadPercent) } else { Ok(value) }
}

fn stack(words: &mut Words) -> Result<Command, Reason> {
    let base = window(next(words)?)?;
    let mut windows: Vec<Window> = Vec::new();
    for word in words {
        let window = window(word)?;
        if windows.len() == MAX_WINDOWS {
            return Err(Reason::TooManyWindows);
        }
        if window == base || windows.contains(&window) {
            return Err(Reason::DuplicateWindow);
        }
        windows.push(window);
    }
    if windows.is_empty() {
        return Err(Reason::MissingArgument);
    }
    Ok(Command::Stack { base, windows })
}

fn border(words: &mut Words) -> Result<Command, Reason> {
    let window = window(next(words)?)?;
    let paint = match next(words)? {
        "clear" => Paint::System,
        "none" => Paint::Nothing,
        text => Paint::Colour(colour(text)?),
    };
    Ok(Command::Border { window, paint })
}

fn next<'line>(words: &mut Words<'line>) -> Result<&'line str, Reason> {
    words.next().ok_or(Reason::MissingArgument)
}

fn target(word: &str) -> Result<Target, Reason> {
    let (handle, journey) = word.split_once('@').ok_or(Reason::BadWindow)?;
    let (at, to) = journey.split_once('>').ok_or(Reason::BadPoint)?;
    Ok(Target { window: window(handle)?, at: point(at)?, to: point(to)? })
}

// <window>@<x>,<y>,<w>,<h>><x>,<y>,<w>,<h>[+<delay ms>][~<duration ms>][!]
fn part(word: &str) -> Result<Part, Reason> {
    let (word, size_at_once) = match word.strip_suffix('!') {
        Some(rest) => (rest, true),
        None => (word, false),
    };
    let (handle, journey) = word.split_once('@').ok_or(Reason::BadWindow)?;
    let (at, rest) = journey.split_once('>').ok_or(Reason::BadRect)?;
    let (rest, duration_ms) = match rest.split_once('~') {
        Some((rest, duration)) => (rest, number(duration).ok_or(Reason::BadDuration)?),
        None => (rest, 0),
    };
    let (to, delay_ms) = match rest.split_once('+') {
        Some((to, delay)) => (to, number(delay).ok_or(Reason::BadDelay)?),
        None => (rest, 0),
    };
    Ok(Part { window: window(handle)?, at: rect(at)?, to: rect(to)?, delay_ms, duration_ms, size_at_once })
}

fn rect(text: &str) -> Result<Rect, Reason> {
    let mut numbers = text.split(',');
    let mut next = || numbers.next().ok_or(Reason::BadRect);
    let origin = Point { x: within_reach(next()?)?, y: within_reach(next()?)? };
    let size = Size { width: side(next()?)?, height: side(next()?)? };
    match numbers.next() {
        Some(_) => Err(Reason::BadRect),
        None => Ok(Rect { origin, size }),
    }
}

fn within_reach(text: &str) -> Result<i32, Reason> {
    coordinate(text).map_err(|_| Reason::BadRect)
}

fn side(text: &str) -> Result<i32, Reason> {
    number::<i32>(text).filter(|side| (1..=MAX_SIDE).contains(side)).ok_or(Reason::BadRect)
}

// <width>,<height>
fn size(text: &str) -> Result<Size, Reason> {
    let (width, height) = text.split_once(',').ok_or(Reason::BadRect)?;
    Ok(Size { width: side(width)?, height: side(height)? })
}

fn point(text: &str) -> Result<Point, Reason> {
    let (x, y) = text.split_once(',').ok_or(Reason::BadPoint)?;
    Ok(Point { x: coordinate(x)?, y: coordinate(y)? })
}

fn window(text: &str) -> Result<Window, Reason> {
    let handle = hexadecimal(text, 1..=16).ok_or(Reason::BadWindow)?;
    usize::try_from(handle).ok().filter(|handle| *handle != 0).map(Window).ok_or(Reason::BadWindow)
}

fn colour(text: &str) -> Result<Rgb, Reason> {
    let value = hexadecimal(text, 6..=6).ok_or(Reason::BadColour)?;
    let [.., red, green, blue] = value.to_be_bytes();
    Ok(Rgb { red, green, blue })
}

fn coordinate(text: &str) -> Result<i32, Reason> {
    let (sign, digits) = match text.strip_prefix('-') {
        Some(digits) => (-1, digits),
        None => (1, text),
    };
    match number::<i32>(digits) {
        Some(distance) if distance <= MAX_COORDINATE => Ok(sign * distance),
        _ => Err(Reason::BadPoint),
    }
}

fn number<Number: FromStr>(text: &str) -> Option<Number> {
    let plain = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    plain.then(|| text.parse().ok()).flatten()
}

fn hexadecimal(text: &str, digits: RangeInclusive<usize>) -> Option<u64> {
    let plain = digits.contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_hexdigit());
    plain.then(|| u64::from_str_radix(text, 16).ok()).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn journey(handle: usize, at: (i32, i32), to: (i32, i32)) -> Target {
        Target { window: Window(handle), at: Point { x: at.0, y: at.1 }, to: Point { x: to.0, y: to.1 } }
    }

    fn refusal(line: &str) -> Reason {
        parse(line).expect_err(line)
    }

    #[test]
    fn reads_a_glide_with_where_each_window_is_and_where_it_goes() {
        let command = parse("glide 7 180 1a2b3c@80,80>1200,340 ABCDEF@-8,0>-1520,-4").unwrap();
        let targets = vec![journey(0x1a2b3c, (80, 80), (1200, 340)), journey(0xabcdef, (-8, 0), (-1520, -4))];
        assert_eq!(command, Some(Command::Glide { id: 7, duration_ms: 180, targets }));
    }

    #[test]
    fn reads_a_jump_as_a_glide_of_no_duration() {
        let command = parse("glide 0 0 f@0,0>9,9").unwrap();
        let targets = vec![journey(0xf, (0, 0), (9, 9))];
        assert_eq!(command, Some(Command::Glide { id: 0, duration_ms: 0, targets }));
    }

    #[test]
    fn reads_release_border_and_stats() {
        let orange = Rgb { red: 0xff, green: 0x88, blue: 0x00 };
        assert_eq!(parse("release 2f0a").unwrap(), Some(Command::Release { window: Window(0x2f0a) }));
        let border = |paint| Some(Command::Border { window: Window(0x2f0a), paint });
        assert_eq!(parse("border 2f0a ff8800").unwrap(), border(Paint::Colour(orange)));
        assert_eq!(parse("border 2f0a clear").unwrap(), border(Paint::System));
        assert_eq!(parse("border 2f0a none").unwrap(), border(Paint::Nothing));
        assert_eq!(parse("stats").unwrap(), Some(Command::Stats));
    }

    #[test]
    fn tolerates_blank_lines_carriage_returns_and_extra_spaces() {
        assert_eq!(parse("").unwrap(), None);
        assert_eq!(parse("  \r").unwrap(), None);
        assert_eq!(parse("  stats \r").unwrap(), Some(Command::Stats));
        assert_eq!(parse("release\t2f0a\r").unwrap(), Some(Command::Release { window: Window(0x2f0a) }));
    }

    #[test]
    fn refuses_what_it_does_not_know() {
        assert_eq!(refusal("resize 2f0a 10,10"), Reason::UnknownCommand);
        assert_eq!(refusal("GLIDE 1 1 f@0,0>1,1"), Reason::UnknownCommand);
        assert_eq!(refusal("stats now"), Reason::UnexpectedArgument);
        assert_eq!(refusal("release 2f0a 2f0b"), Reason::UnexpectedArgument);
        assert_eq!(refusal("border 2f0a ff8800 thick"), Reason::UnexpectedArgument);
    }

    #[test]
    fn refuses_a_glide_that_is_incomplete() {
        assert_eq!(refusal("glide"), Reason::MissingArgument);
        assert_eq!(refusal("glide 1"), Reason::MissingArgument);
        assert_eq!(refusal("glide 1 100"), Reason::MissingArgument);
        assert_eq!(refusal("release"), Reason::MissingArgument);
        assert_eq!(refusal("border 2f0a"), Reason::MissingArgument);
    }

    #[test]
    fn refuses_numbers_that_are_not_plain_digits() {
        assert_eq!(refusal("glide +1 100 f@0,0>1,1"), Reason::BadId);
        assert_eq!(refusal("glide -1 100 f@0,0>1,1"), Reason::BadId);
        assert_eq!(refusal("glide 4294967296 100 f@0,0>1,1"), Reason::BadId);
        assert_eq!(refusal("glide 1 1.5 f@0,0>1,1"), Reason::BadDuration);
        assert_eq!(refusal("glide 1 fast f@0,0>1,1"), Reason::BadDuration);
    }

    #[test]
    fn refuses_windows_that_are_not_handles() {
        assert_eq!(refusal("glide 1 100 0@0,0>1,1"), Reason::BadWindow);
        assert_eq!(refusal("glide 1 100 0x1f@0,0>1,1"), Reason::BadWindow);
        assert_eq!(refusal("glide 1 100 +1f@0,0>1,1"), Reason::BadWindow);
        assert_eq!(refusal("glide 1 100 12345678901234567@0,0>1,1"), Reason::BadWindow);
        assert_eq!(refusal("glide 1 100 1f"), Reason::BadWindow);
        assert_eq!(refusal("release window"), Reason::BadWindow);
    }

    #[test]
    fn refuses_a_target_without_both_of_its_points() {
        assert_eq!(refusal("glide 1 100 1f@10,20"), Reason::BadPoint);
        assert_eq!(refusal("glide 1 100 1f@10,20>"), Reason::BadPoint);
        assert_eq!(refusal("glide 1 100 1f@>10,20"), Reason::BadPoint);
        assert_eq!(refusal("glide 1 100 1f@10,20>30,40>50,60"), Reason::BadPoint);
    }

    #[test]
    fn refuses_points_that_are_not_two_whole_coordinates() {
        assert_eq!(refusal("glide 1 100 1f@0,0>10"), Reason::BadPoint);
        assert_eq!(refusal("glide 1 100 1f@0,0>10,"), Reason::BadPoint);
        assert_eq!(refusal("glide 1 100 1f@0,0>10,20,30"), Reason::BadPoint);
        assert_eq!(refusal("glide 1 100 1f@0,0>+10,20"), Reason::BadPoint);
        assert_eq!(refusal("glide 1 100 1f@--10,20>0,0"), Reason::BadPoint);
        assert_eq!(refusal("glide 1 100 1f@1.5,20>0,0"), Reason::BadPoint);
        assert_eq!(refusal("glide 1 100 1f@0,0>1000001,0"), Reason::BadPoint);
        assert_eq!(refusal("glide 1 100 1f@0,-1000001>0,0"), Reason::BadPoint);
    }

    #[test]
    fn accepts_the_furthest_coordinates() {
        let command = parse("glide 1 100 1f@-1000000,1000000>1000000,-1000000").unwrap();
        let far = MAX_COORDINATE;
        let targets = vec![journey(0x1f, (-far, far), (far, -far))];
        assert_eq!(command, Some(Command::Glide { id: 1, duration_ms: 100, targets }));
    }

    #[test]
    fn refuses_a_window_named_twice_in_one_glide() {
        assert_eq!(refusal("glide 1 100 1f@0,0>1,1 2f@0,0>1,1 1F@0,0>5,5"), Reason::DuplicateWindow);
    }

    #[test]
    fn refuses_more_windows_than_one_glide_may_carry() {
        let windows =
            |count: usize| (1..=count).map(|handle| format!(" {handle:x}@0,0>1,1")).collect::<String>();
        assert!(parse(&format!("glide 1 100{}", windows(MAX_WINDOWS))).is_ok());
        assert_eq!(refusal(&format!("glide 1 100{}", windows(MAX_WINDOWS + 1))), Reason::TooManyWindows);
    }

    #[test]
    fn the_largest_glide_fits_in_one_line() {
        let furthest = format!("-{MAX_COORDINATE},-{MAX_COORDINATE}");
        let widest = |handle: u64| format!(" {handle:x}@{furthest}>{furthest}");
        let windows: String = (0..MAX_WINDOWS as u64).map(|index| widest(u64::MAX - index)).collect();
        let line = format!("glide {} {}{windows}", u32::MAX, u32::MAX);
        assert!(line.len() <= MAX_LINE_BYTES);
        assert!(parse(&line).is_ok());
    }

    fn rectangle(x: i32, y: i32, width: i32, height: i32) -> Rect {
        Rect { origin: Point { x, y }, size: Size { width, height } }
    }

    #[test]
    fn reads_a_play_with_each_windows_frame_delay_and_duration() {
        let line = "play 7 1a2b@80,80,400,300>1200,340,640,480+120~180 ABC@-8,0,200,120>-8,0,200,120";
        let parts = vec![
            Part {
                window: Window(0x1a2b),
                at: rectangle(80, 80, 400, 300),
                to: rectangle(1200, 340, 640, 480),
                delay_ms: 120,
                duration_ms: 180,
                size_at_once: false,
            },
            Part {
                window: Window(0xabc),
                at: rectangle(-8, 0, 200, 120),
                to: rectangle(-8, 0, 200, 120),
                delay_ms: 0,
                duration_ms: 0,
                size_at_once: false,
            },
        ];
        assert_eq!(parse(line).unwrap(), Some(Command::Play { id: 7, parts }));
    }

    #[test]
    fn reads_a_delay_or_a_duration_alone() {
        let part = |text: &str| match parse(&format!("play 1 f@0,0,9,9>1,1,9,9{text}")).unwrap() {
            Some(Command::Play { parts, .. }) => (parts[0].delay_ms, parts[0].duration_ms),
            other => panic!("{other:?}"),
        };
        assert_eq!(part("+40"), (40, 0));
        assert_eq!(part("~250"), (0, 250));
        assert_eq!(part("+40~250"), (40, 250));
    }

    #[test]
    fn reads_whether_a_window_takes_its_size_at_once() {
        let at_once = |text: &str| match parse(&format!("play 1 f@0,0,9,9>1,1,20,20{text}")).unwrap() {
            Some(Command::Play { parts, .. }) => parts[0].size_at_once,
            other => panic!("{other:?}"),
        };
        assert!(!at_once("~250"));
        assert!(at_once("~250!"));
        assert!(at_once("+40~250!"));
        assert!(at_once("!"));
        assert_eq!(refusal("play 1 f@0,0,9,9>1,1,20,20!~250"), Reason::BadRect);
        assert_eq!(refusal("play 1 f@0,0,9,9>1,1,20,20~250!!"), Reason::BadDuration);
    }

    #[test]
    fn refuses_a_play_that_is_incomplete_or_misordered() {
        assert_eq!(refusal("play"), Reason::MissingArgument);
        assert_eq!(refusal("play 1"), Reason::MissingArgument);
        assert_eq!(refusal("play x f@0,0,9,9>1,1,9,9"), Reason::BadId);
        assert_eq!(refusal("play 1 f"), Reason::BadWindow);
        assert_eq!(refusal("play 1 f@0,0,9,9"), Reason::BadRect);
        assert_eq!(refusal("play 1 f@0,0>1,1"), Reason::BadRect);
        assert_eq!(refusal("play 1 f@0,0,9,9>1,1,9,9~250+40"), Reason::BadDuration);
        assert_eq!(refusal("play 1 f@0,0,9,9>1,1,9,9+soon"), Reason::BadDelay);
        assert_eq!(refusal("play 1 f@0,0,9,9>1,1,9,9~1.5"), Reason::BadDuration);
    }

    #[test]
    fn refuses_frames_that_are_not_a_place_and_a_real_size() {
        assert_eq!(refusal("play 1 f@0,0,9,9>1,1,0,9"), Reason::BadRect);
        assert_eq!(refusal("play 1 f@0,0,9,9>1,1,9,-9"), Reason::BadRect);
        assert_eq!(refusal("play 1 f@0,0,9,9>1,1,9,100001"), Reason::BadRect);
        assert_eq!(refusal("play 1 f@0,0,9,9>1,1,9"), Reason::BadRect);
        assert_eq!(refusal("play 1 f@0,0,9,9>1,1,9,9,9"), Reason::BadRect);
        assert_eq!(refusal("play 1 f@0,0,9,9>1000001,1,9,9"), Reason::BadRect);
        assert_eq!(refusal("play 1 f@0,0,9,9>1.5,1,9,9"), Reason::BadRect);
    }

    #[test]
    fn refuses_a_window_named_twice_or_too_many_in_one_play() {
        let parts = |count: usize| {
            (1..=count).map(|handle| format!(" {handle:x}@0,0,9,9>1,1,9,9")).collect::<String>()
        };
        assert_eq!(refusal("play 1 1f@0,0,9,9>1,1,9,9 1F@0,0,9,9>5,5,9,9"), Reason::DuplicateWindow);
        assert!(parse(&format!("play 1{}", parts(MAX_PLAY_WINDOWS))).is_ok());
        assert_eq!(refusal(&format!("play 1{}", parts(MAX_PLAY_WINDOWS + 1))), Reason::TooManyWindows);
    }

    #[test]
    fn the_largest_play_fits_in_one_line() {
        let furthest = format!("-{MAX_COORDINATE},-{MAX_COORDINATE},{MAX_SIDE},{MAX_SIDE}");
        let longest = u32::MAX;
        let widest = |handle: u64| format!(" {handle:x}@{furthest}>{furthest}+{longest}~{longest}!");
        let parts: String = (0..MAX_PLAY_WINDOWS as u64).map(|index| widest(u64::MAX - index)).collect();
        let line = format!("play {longest}{parts}");
        assert!(line.len() <= MAX_LINE_BYTES, "{} bytes", line.len());
        assert!(parse(&line).is_ok());
    }

    #[test]
    fn reads_a_stack_from_the_bottom_up_above_its_base() {
        let windows = vec![Window(0xc), Window(0xa), Window(0xb)];
        assert_eq!(
            parse("stack 2f0a c a b").unwrap(),
            Some(Command::Stack { base: Window(0x2f0a), windows })
        );
    }

    #[test]
    fn refuses_a_stack_that_is_incomplete_or_repeats_a_window() {
        assert_eq!(refusal("stack"), Reason::MissingArgument);
        assert_eq!(refusal("stack 2f0a"), Reason::MissingArgument);
        assert_eq!(refusal("stack 2f0a a top"), Reason::BadWindow);
        assert_eq!(refusal("stack 2f0a a b A"), Reason::DuplicateWindow);
        assert_eq!(refusal("stack 2f0a a 2F0A"), Reason::DuplicateWindow);
        let windows = |count: usize| (1..=count).map(|handle| format!(" {handle:x}")).collect::<String>();
        assert!(parse(&format!("stack ffff{}", windows(MAX_WINDOWS))).is_ok());
        assert_eq!(refusal(&format!("stack ffff{}", windows(MAX_WINDOWS + 1))), Reason::TooManyWindows);
    }

    #[test]
    fn refuses_colours_that_are_not_six_hex_digits() {
        assert_eq!(refusal("border 2f0a f80"), Reason::BadColour);
        assert_eq!(refusal("border 2f0a #ff8800"), Reason::BadColour);
        assert_eq!(refusal("border 2f0a ff8800ff"), Reason::BadColour);
        assert_eq!(refusal("border 2f0a orange"), Reason::BadColour);
        assert_eq!(refusal("border 2f0a None"), Reason::BadColour);
        assert_eq!(refusal("border 2f0a nothing"), Reason::BadColour);
    }

    #[test]
    fn writes_each_event_as_one_line_of_text() {
        let report = Report { frames: 90, missed: 1, mean_us: 85, worst_us: 240 };
        let refused = |window, reason| Event::Refused { window, reason }.to_string();
        assert_eq!(Event::Ready { parent_pid: 4242 }.to_string(), "ready 1 4242");
        assert_eq!(Event::Settled { id: 7 }.to_string(), "settled 7");
        assert_eq!(refused(Some(Window(0x2F0A)), Reason::NotParentWindow), "refused 2f0a not-parent-window");
        assert_eq!(refused(None, Reason::UnknownCommand), "refused - unknown-command");
        assert_eq!(
            refused(Some(Window(0x2f0a)), Reason::BorderFailed(-2147024891)),
            "refused 2f0a border-failed:80070005"
        );
        assert_eq!(Event::Stats(report).to_string(), "stats frames=90 missed=1 mean_us=85 worst_us=240");
    }

    fn plan_of(line: &str) -> Vec<PlanPart> {
        match parse(line).unwrap() {
            Some(Command::Plan { parts, .. }) => parts,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn reads_a_plan_with_springs_arrivals_and_leavings() {
        let line = "plan 9 1a@1056,24,1366,1336>1056,24,1366,1336;after=20;spring=300,15;arrive=pop,86,80,26 \
                    2b@0,0,400,300>40,60,400,300;spring=220;size=now;arrive=unfold,100,1900,104,88,90,14 \
                    3c@500,500,400,300>500,536,400,300;spring=240;leave=sink,110 \
                    4d@10,10,200,120>10,10,200,120;fade=60,150";
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        let parts = plan_of(&line);
        assert_eq!(parts.len(), 4);
        assert_eq!(parts[0].window, Window(0x1a));
        assert_eq!(parts[0].to, rectangle(1056, 24, 1366, 1336));
        assert_eq!(parts[0].after_ms, 20);
        assert_eq!(parts[0].travel, Travel { duration_ms: 300, bounce_percent: 15 });
        assert_eq!(
            parts[0].showing,
            Showing::Arrive(Arrival::Pop { scale_percent: 86, fade_ms: 80, bounce_percent: 26 })
        );
        assert!(parts[1].size_now);
        assert_eq!(parts[1].travel, Travel { duration_ms: 220, bounce_percent: 0 });
        let from = rectangle(100, 1900, 104, 88);
        assert_eq!(
            parts[1].showing,
            Showing::Arrive(Arrival::Unfold { from, fade_ms: 90, bounce_percent: 14 })
        );
        assert_eq!(parts[2].showing, Showing::Leave(Leaving::Sink { fade_ms: 110 }));
        assert_eq!(parts[3].showing, Showing::Fade { opacity_percent: 60, duration_ms: 150 });
        assert_eq!(parts[3].travel, Travel::default());
        assert!(parts.iter().all(|part| part.via.is_none()));
    }

    #[test]
    fn reads_a_stop_on_the_way() {
        let via = |field: &str| plan_of(&format!("plan 1 f@0,0,9,9>100,0,9,9;spring=217;{field}"))[0].via;
        let rect = rectangle(86, 0, 9, 9);
        assert_eq!(via("via=86,0,9,9,300"), Some(Via { rect, then_ms: 300, finish_ms: None }));
        assert_eq!(via("via=86,0,9,9,300,150"), Some(Via { rect, then_ms: 300, finish_ms: Some(150) }));
        assert_eq!(via("fade=100,80;via=86,0,9,9,300").map(|via| via.then_ms), Some(300));
    }

    #[test]
    fn reads_whether_a_plan_is_marked_above_and_only_directly_after_its_id() {
        let marked = |line: &str| match parse(line).unwrap() {
            Some(Command::Plan { above, parts, .. }) => (above, parts.len()),
            other => panic!("{other:?}"),
        };
        assert_eq!(marked("plan 3 above f@0,0,9,9>1,1,9,9 e@0,0,9,9>1,1,9,9"), (true, 2));
        assert_eq!(marked("plan 3 f@0,0,9,9>1,1,9,9"), (false, 1));
        assert_eq!(refusal("plan 3 f@0,0,9,9>1,1,9,9 above"), Reason::BadWindow);
        assert_eq!(refusal("plan 3 above above f@0,0,9,9>1,1,9,9"), Reason::BadWindow);
        assert_eq!(refusal("plan 3 ABOVE f@0,0,9,9>1,1,9,9"), Reason::BadWindow);
        assert_eq!(refusal("plan above 3 f@0,0,9,9>1,1,9,9"), Reason::BadId);
        assert_eq!(refusal("plan 3 above"), Reason::MissingArgument);
        assert_eq!(refusal("plan 3 f@0,0,9,9>1,1,9,9;above"), Reason::BadField);
    }

    #[test]
    fn the_largest_plan_marked_above_fits_in_one_line() {
        let far = format!("-{MAX_COORDINATE},-{MAX_COORDINATE},{MAX_SIDE},{MAX_SIDE}");
        let longest = u32::MAX;
        let widest = |handle: u64| {
            format!(
                " {handle:x}@{far}>{far};after={longest};spring={longest},90;size=now;arrive=unfold,{far},{longest},90"
            )
        };
        let parts: String = (0..MAX_PLAN_WINDOWS as u64).map(|index| widest(u64::MAX - index)).collect();
        let line = format!("plan {longest} above{parts}");
        assert!(line.len() <= MAX_LINE_BYTES_TWO, "{} bytes", line.len());
        assert!(matches!(parse(&line), Ok(Some(Command::Plan { above: true, .. }))));
    }

    #[test]
    fn says_what_it_knows_beyond_its_greeting_on_a_line_of_its_own() {
        assert_eq!(Event::Knows.to_string(), "knows above");
    }

    #[test]
    fn reads_every_arrival_and_leaving_style() {
        let showing = |field: &str| plan_of(&format!("plan 1 f@0,0,9,9>0,0,9,9;{field}"))[0].showing;
        let from = rectangle(-20, 5, 300, 200);
        assert_eq!(
            showing("arrive=glide,-20,5,300,200"),
            Showing::Arrive(Arrival::Glide { from, fade_ms: 0 })
        );
        assert_eq!(
            showing("arrive=glide,-20,5,300,200,60"),
            Showing::Arrive(Arrival::Glide { from, fade_ms: 60 })
        );
        assert_eq!(showing("arrive=lift,44,110"), Showing::Arrive(Arrival::Lift { by: 44, fade_ms: 110 }));
        assert_eq!(showing("arrive=lift,-44,110"), Showing::Arrive(Arrival::Lift { by: -44, fade_ms: 110 }));
        assert_eq!(showing("leave=glide,90"), Showing::Leave(Leaving::Glide { fade_ms: 90 }));
        assert_eq!(showing("leave=fold,90"), Showing::Leave(Leaving::Fold { fade_ms: 90 }));
    }

    #[test]
    fn refuses_a_plan_part_it_cannot_read() {
        let part = |fields: &str| refusal(&format!("plan 1 f@0,0,9,9>1,1,9,9{fields}"));
        assert_eq!(refusal("plan 1"), Reason::MissingArgument);
        assert_eq!(refusal("plan x f@0,0,9,9>1,1,9,9"), Reason::BadId);
        assert_eq!(part(";spring"), Reason::BadField);
        assert_eq!(part(";colour=red"), Reason::BadField);
        assert_eq!(part(";size=later"), Reason::BadField);
        assert_eq!(part(";after=10;after=20"), Reason::BadField);
        assert_eq!(part(";arrive=pop,86,80,26;leave=sink,100"), Reason::BadField);
        assert_eq!(part(";fade=50,100;arrive=lift,10,100"), Reason::BadField);
        assert_eq!(part(";spring=300,91"), Reason::BadPercent);
        assert_eq!(part(";spring=300,1.5"), Reason::BadPercent);
        assert_eq!(part(";spring=fast"), Reason::BadDuration);
        assert_eq!(part(";fade=101,100"), Reason::BadPercent);
        assert_eq!(part(";arrive=pop,0,80,26"), Reason::BadPercent);
        assert_eq!(part(";arrive=pop,86,80"), Reason::BadField);
        assert_eq!(part(";arrive=spin,1,2"), Reason::BadStyle);
        assert_eq!(part(";leave=vanish,100"), Reason::BadStyle);
        assert_eq!(part(";arrive=unfold,0,0,0,9,90,14"), Reason::BadRect);
        assert_eq!(part(";after=-5"), Reason::BadDelay);
        assert_eq!(part(";via=1,2,30,40"), Reason::BadField);
        assert_eq!(part(";via=1,2,30,40,300,150,9"), Reason::BadField);
        assert_eq!(part(";via=1,2,30,40,soon"), Reason::BadDelay);
        assert_eq!(part(";via=1,2,30,40,300,quick"), Reason::BadDuration);
        assert_eq!(part(";via=1,2,0,40,300"), Reason::BadRect);
        assert_eq!(part(";via=1,2,30,40,300;arrive=lift,44,110"), Reason::BadField);
        assert_eq!(part(";leave=sink,110;via=1,2,30,40,300"), Reason::BadField);
        assert_eq!(refusal("plan 1 1f@0,0,9,9>1,1,9,9 1F@0,0,9,9>5,5,9,9"), Reason::DuplicateWindow);
    }

    #[test]
    fn the_largest_plan_fits_in_one_line() {
        let far = format!("-{MAX_COORDINATE},-{MAX_COORDINATE},{MAX_SIDE},{MAX_SIDE}");
        let longest = u32::MAX;
        let widest = |handle: u64| {
            format!(
                " {handle:x}@{far}>{far};after={longest};spring={longest},90;size=now;arrive=unfold,{far},{longest},90"
            )
        };
        let parts: String = (0..MAX_PLAN_WINDOWS as u64).map(|index| widest(u64::MAX - index)).collect();
        let line = format!("plan {longest}{parts}");
        assert!(line.len() <= MAX_LINE_BYTES_TWO, "{} bytes", line.len());
        assert!(parse(&line).is_ok());
        assert_eq!(refusal(&format!("{line}{}", widest(1))), Reason::TooManyWindows);
    }

    #[test]
    fn reads_small_moves_with_a_point_a_strength_and_a_delay() {
        let line = "gesture 4 1a:nod 2b:lean:1200,-40 3c:recoil:5,6*50+120 4d:breathe+30 5e:settle*150";
        let Some(Command::Gesture { id, moves }) = parse(line).unwrap() else { panic!() };
        assert_eq!(id, 4);
        let small = |handle, name, toward: Option<(i32, i32)>, strength_percent, after_ms| Move {
            window: Window(handle),
            name,
            toward: toward.map(|(x, y)| Point { x, y }),
            strength_percent,
            after_ms,
        };
        assert_eq!(
            moves,
            vec![
                small(0x1a, Name::Nod, None, 100, 0),
                small(0x2b, Name::Lean, Some((1200, -40)), 100, 0),
                small(0x3c, Name::Recoil, Some((5, 6)), 50, 120),
                small(0x4d, Name::Breathe, None, 100, 30),
                small(0x5e, Name::Settle, None, 150, 0),
            ]
        );
    }

    #[test]
    fn refuses_small_moves_it_does_not_know() {
        assert_eq!(refusal("gesture 1"), Reason::MissingArgument);
        assert_eq!(refusal("gesture 1 1a"), Reason::BadGesture);
        assert_eq!(refusal("gesture 1 1a:wave"), Reason::BadGesture);
        assert_eq!(refusal("gesture 1 1a:lean:10"), Reason::BadPoint);
        assert_eq!(refusal("gesture 1 1a:lean:10,10:20,20"), Reason::BadGesture);
        assert_eq!(refusal("gesture 1 1a:nod*401"), Reason::BadPercent);
        assert_eq!(refusal("gesture 1 1a:nod+soon"), Reason::BadDelay);
        assert_eq!(refusal("gesture 1 1a:nod 1A:shake"), Reason::DuplicateWindow);
    }

    #[test]
    fn reads_what_size_a_page_has_drawn_itself_at() {
        let painted = parse("painted 2f0a 1944,1336").unwrap();
        assert_eq!(
            painted,
            Some(Command::Painted { window: Window(0x2f0a), size: Size { width: 1944, height: 1336 } })
        );
        assert_eq!(refusal("painted 2f0a"), Reason::MissingArgument);
        assert_eq!(refusal("painted 2f0a 1944"), Reason::BadRect);
        assert_eq!(refusal("painted 2f0a 0,10"), Reason::BadRect);
        assert_eq!(refusal("painted 2f0a 10,10 more"), Reason::UnexpectedArgument);
    }

    #[test]
    fn reads_facts_and_trace() {
        assert_eq!(parse("facts").unwrap(), Some(Command::Facts));
        assert_eq!(parse("trace on").unwrap(), Some(Command::Trace(true)));
        assert_eq!(parse("trace off").unwrap(), Some(Command::Trace(false)));
        assert_eq!(refusal("trace"), Reason::MissingArgument);
        assert_eq!(refusal("trace loud"), Reason::UnexpectedArgument);
        assert_eq!(refusal("facts now"), Reason::UnexpectedArgument);
    }

    #[test]
    fn writes_the_new_events_as_one_line_of_text() {
        assert_eq!(Event::ReadyTwo { parent_pid: 4242, scaled: true }.to_string(), "ready 2 4242 scaled");
        assert_eq!(Event::ReadyTwo { parent_pid: 4242, scaled: false }.to_string(), "ready 2 4242 in-place");
        let fallback = Event::InPlace { window: Window(0x2f0a), reason: Fallback::NoPicture(-2147024809) };
        assert_eq!(fallback.to_string(), "in-place 2f0a no-picture:80070057");
        let facts = Facts {
            frames: 30,
            late: 1,
            worst_gap_us: 33_400,
            mean_issue_us: 410,
            worst_issue_us: 900,
            pictures: 12,
            composed: Some(31),
            refreshes: 31,
        };
        assert_eq!(
            Event::Facts(facts).to_string(),
            "facts frames=30 late=1 worst_gap_us=33400 mean_issue_us=410 worst_issue_us=900 pictures=12 refreshes=31 composed=31"
        );
        let frame = FrameFacts {
            qpc_us: 99,
            gap_us: 16_667,
            issue_us: 300,
            windows: 3,
            pictures: 1,
            late: 0,
            composed: None,
            drawn: Vec::new(),
            gone: Vec::new(),
        };
        assert_eq!(
            Event::Frame(frame).to_string(),
            "frame 99 gap=16667 issue=300 windows=3 pictures=1 late=0 composed=-"
        );
    }

    #[test]
    fn a_traced_frame_says_where_each_picture_it_drew_stands_and_which_it_took_away() {
        let frame = FrameFacts {
            qpc_us: 7,
            windows: 1,
            pictures: 2,
            composed: Some(3),
            drawn: vec![
                (Window(0x2f0a), rectangle(-8, 40, 600, 400), 255),
                (Window(0xb), rectangle(1, 2, 3, 4), 0),
            ],
            gone: vec![Window(0xc), Window(0xd)],
            ..FrameFacts::default()
        };
        assert_eq!(
            Event::Frame(frame).to_string(),
            "frame 7 gap=0 issue=0 windows=1 pictures=2 late=0 composed=3 drawn=2f0a:-8,40,600,400,255;b:1,2,3,4,0 gone=c,d"
        );
    }
}
