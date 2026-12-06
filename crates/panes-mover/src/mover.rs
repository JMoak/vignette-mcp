use std::io::{self, Write};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::bands::{Bands, Lifted};
use crate::bodies::{Bodies, Measured, Output, Pictured, Shown};
use crate::protocol::{
    Command, Event, Fallback, FrameFacts, Move as SmallMove, Paint, Part, PlanPart, Reason, Target,
};
use crate::screen::{Point, Rect, Size, Sizing, Standing, Window};
use crate::stats::{FactsLog, FrameStats};
use crate::tracks::{Frame, Leg, Move, Resize, Role, Tracks};
use crate::win32::{self, After, Host, Picture, Placement};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Issue {
    Async,
    Defer,
}

pub struct Mover {
    desk: Arc<Desk>,
}

impl Mover {
    pub fn start(parent_pid: u32, issue: Issue) -> Mover {
        let desk = Arc::new(Desk::new(parent_pid, issue));
        let pacer = Arc::clone(&desk);
        thread::spawn(move || pacer.keep_pace());
        Mover { desk }
    }

    pub fn obey(&self, command: Command) {
        match command {
            Command::Glide { id, duration_ms, targets } => self.desk.glide(id, duration_ms, &targets),
            Command::Play { id, parts } => self.desk.play(id, &parts),
            Command::Stack { base, windows } => self.desk.stack(base, &windows),
            Command::Release { window } => self.desk.release(window),
            Command::Border { window, paint } => self.desk.border(window, paint),
            Command::Stats => self.desk.report_stats(),
            Command::Plan { id, above, parts } => self.desk.plan(id, above, &parts),
            Command::Gesture { id, moves } => self.desk.gesture(id, &moves),
            Command::Facts => self.desk.report_facts(),
            Command::Trace(on) => self.desk.state().tracing = on,
            Command::Painted { window, size } => self.desk.painted(window, size),
        }
    }

    /// Leaves every window as `release` would: nothing half-faded, no picture standing in.
    pub fn finish(&self) {
        self.desk.finish();
    }

    pub fn refuse(&self, reason: Reason) {
        emit(&Event::Refused { window: None, reason });
    }
}

impl Issue {
    pub fn named(name: &str) -> Option<Issue> {
        match name {
            "async" => Some(Issue::Async),
            "defer" => Some(Issue::Defer),
            _ => None,
        }
    }

    fn apply(self, placements: &[Placement]) {
        if self == Issue::Async || !win32::place_as_one_batch(placements) {
            win32::place_each_async(placements);
        }
    }
}

pub fn emit(event: &Event) {
    let mut out = io::stdout().lock();
    if writeln!(out, "{event}").and_then(|()| out.flush()).is_err() {
        std::process::exit(0);
    }
}

const FALLBACK_REFRESH: Duration = Duration::from_millis(16);
const FALLBACK_REFRESH_US: u64 = 16_667;
const FASTEST_REFRESH_US: u64 = 1_000;

struct Desk {
    parent_pid: u32,
    issue: Issue,
    started: Instant,
    state: Mutex<State>,
    gliding: Condvar,
}

#[derive(Default)]
struct State {
    tracks: Tracks,
    bodies: Bodies,
    stats: FrameStats,
    facts: FactsLog,
    tracing: bool,
    shelves: Shelves,
    lifted: Lifted,
}

impl State {
    fn is_idle(&self) -> bool {
        self.tracks.is_idle() && self.bodies.is_idle()
    }
}

/// The mover's own windows, where the compositor draws pictures of its parent's windows: one for
/// windows that stand on their own (the console) and one for windows another owns (its panes).
/// Each stands directly above the highest window it pictures, so a picture overlaps the other
/// windows as its window would: the console's picture is never drawn over a pane.
#[derive(Default)]
struct Shelves {
    alone: Shelf,
    owned: Shelf,
    failed: bool,
}

#[derive(Default)]
struct Shelf {
    host: Option<Host>,
    shown: bool,
    // A picture was added since the host was last placed above its windows.
    unplaced: bool,
    // Each window's picture and what it last drew.
    pictures: Vec<(Window, Picture, Option<Pictured>)>,
}

impl Shelves {
    // The host is made the first time a picture is wanted; if it cannot be, every scaled style
    // is played in place from then on.
    fn make_picture(&mut self, window: Window) -> Result<(), Fallback> {
        self.take_away(window);
        let shelf = if win32::is_owned(window) { &mut self.owned } else { &mut self.alone };
        if shelf.host.is_none() && !self.failed {
            shelf.host = Host::make();
            self.failed = shelf.host.is_none();
        }
        let host = shelf.host.as_ref().ok_or(Fallback::NoHost)?;
        let picture = host.picture_of(window).map_err(Fallback::NoPicture)?;
        // A host draws its pictures in the order they were made. One made for a window that
        // stands under windows already pictured goes under theirs: each of theirs is made again
        // above it, drawn as it was, and only then is the old one taken away, so none is missing
        // from a frame.
        let mut windows: Vec<Window> = shelf.pictures.iter().map(|(pictured, ..)| *pictured).collect();
        windows.push(window);
        let order = win32::lowest_first(&windows);
        let above =
            order.iter().position(|pictured| *pictured == window).map_or(&[][..], |at| &order[at + 1..]);
        shelf.pictures.push((window, picture, None));
        for pictured in above {
            let Some(index) = shelf.pictures.iter().position(|(held, ..)| held == pictured) else { continue };
            let Ok(again) = host.picture_of(*pictured) else { continue };
            if let Some(last) = &shelf.pictures[index].2 {
                draw_picture(host, &again, last);
            }
            let (_, old, last) = shelf.pictures.remove(index);
            shelf.pictures.push((*pictured, again, last));
            drop(old);
        }
        shelf.unplaced = true;
        Ok(())
    }

    fn take_away(&mut self, window: Window) {
        for shelf in [&mut self.alone, &mut self.owned] {
            shelf.pictures.retain(|(pictured, ..)| *pictured != window);
        }
    }

    fn draw(&mut self, drawn: &Pictured) {
        for shelf in [&mut self.alone, &mut self.owned] {
            let found = shelf.pictures.iter_mut().find(|(window, ..)| *window == drawn.window);
            if let (Some(host), Some((_, picture, last))) = (&shelf.host, found) {
                draw_picture(host, picture, drawn);
                *last = Some(*drawn);
            }
        }
    }

    fn hosts(&self) -> Vec<Window> {
        [&self.alone, &self.owned].iter().filter_map(|shelf| shelf.host.as_ref().map(Host::window)).collect()
    }

    // Each host is shown while it holds a picture, above the highest window it pictures, and
    // hidden when it holds none.
    // The console's host goes directly above the console, under the panes' host if that stands
    // there (its panes always stand above the console); the panes' host goes above the highest
    // pane, passing over the console's host.
    fn show_while_pictured(&mut self) {
        let hosts = self.hosts();
        for (shelf, skipping) in [(&mut self.alone, &[][..]), (&mut self.owned, &hosts[..])] {
            let Some(host) = shelf.host.as_mut() else { continue };
            if shelf.pictures.is_empty() {
                if shelf.shown {
                    host.hide();
                    shelf.shown = false;
                }
                continue;
            }
            if !shelf.shown || shelf.unplaced {
                let windows: Vec<Window> = shelf.pictures.iter().map(|(window, ..)| *window).collect();
                host.show_above(win32::highest_of(&windows), skipping);
                shelf.shown = true;
                shelf.unplaced = false;
            }
        }
        // Whatever else moved them (a console kept always on top is put back on top by its app),
        // the console's pictures never stand over its panes'.
        if let (Some(alone), Some(owned)) = (&self.alone.host, &self.owned.host)
            && self.alone.shown
            && self.owned.shown
            && win32::lowest_first(&[alone.window(), owned.window()]).first() == Some(&owned.window())
        {
            alone.put_under(owned.window());
        }
    }

    // After windows of an act marked above changed band: each host showing goes back directly
    // above its windows, in their band; once no window is raised, a hidden host leaves the top
    // band too, so nothing of the act is left on top.
    fn follow_their_windows(&mut self, lifting: bool) {
        self.alone.unplaced = true;
        self.owned.unplaced = true;
        self.show_while_pictured();
        if !lifting {
            for shelf in [&self.alone, &self.owned] {
                if let (Some(host), false) = (&shelf.host, shelf.shown) {
                    host.leave_top_band();
                }
            }
        }
    }
}

/// The order windows stand in, as an act marked above changes it (`bands`).
struct SystemBands<'a> {
    shelves: &'a mut Shelves,
}

impl Bands for SystemBands<'_> {
    fn on_top(&self, window: Window) -> bool {
        win32::is_topmost(window)
    }

    fn raise(&mut self, window: Window) {
        win32::to_top_band(window);
    }

    fn lower(&mut self, window: Window, under: Option<Window>) {
        win32::to_ordinary_band(window, under);
    }

    fn hosts(&mut self, lifting: bool) {
        self.shelves.follow_their_windows(lifting);
    }
}

/// What a thumbnail draws: where on the screen, and what of its window (in the client area's own
/// pixels, or the whole window's when `client_only` is false).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Piece {
    rect: Rect,
    source: Option<Rect>,
    client_only: bool,
}

// A picture as its thumbnail draws it. A page shown at its own size is cut off where the frame
// reaches beyond what it has drawn, never stretched; a window with a title bar of its own (the
// console) keeps it, the picture reaching up over it and the source counted from the window's
// own corner.
fn draw_picture(host: &Host, picture: &Picture, drawn: &Pictured) {
    let Piece { rect, source, client_only } = piece_of(drawn);
    host.draw(picture, rect, source, client_only, drawn.opacity);
}

fn piece_of(drawn: &Pictured) -> Piece {
    let rect = drawn.rect;
    let (page, inset) = match drawn.shown {
        Shown::Whole => return Piece { rect, source: None, client_only: true },
        Shown::Part(size) => {
            return Piece {
                rect,
                source: Some(Rect { origin: Point { x: 0, y: 0 }, size }),
                client_only: true,
            };
        }
        Shown::Own { page, inset } => (page, inset),
    };
    let width = rect.size.width.min(page.width).max(1);
    let height = rect.size.height.min(page.height).max(1);
    let caption = inset.y.max(0);
    let corner = if caption == 0 { Point { x: 0, y: 0 } } else { Point { x: inset.x, y: 0 } };
    let size = Size { width, height: height + caption };
    Piece {
        rect: Rect { origin: Point { x: rect.origin.x, y: rect.origin.y - caption }, size },
        source: Some(Rect { origin: corner, size }),
        client_only: caption == 0,
    }
}

type Refusals = Vec<(Window, Reason)>;

impl Desk {
    fn new(parent_pid: u32, issue: Issue) -> Desk {
        Desk { parent_pid, issue, started: Instant::now(), state: Mutex::default(), gliding: Condvar::new() }
    }

    fn glide(&self, id: u32, duration_ms: u32, targets: &[Target]) {
        let mut refused = Refusals::new();
        let settled = {
            let mut state = self.state();
            let windows: Vec<Window> = targets.iter().map(|target| target.window).collect();
            let (carried, mut settled) = self.take_out_of_plans(&mut state, &windows);
            let legs = self.legs(&state.tracks, &carried, targets, &mut refused);
            settled.extend(state.tracks.start(id, self.now_us(), duration_ms, &legs));
            settled
        };
        self.gliding.notify_one();
        announce(refused, settled);
    }

    fn play(&self, id: u32, parts: &[Part]) {
        let mut refused = Refusals::new();
        let settled = {
            let mut state = self.state();
            let windows: Vec<Window> = parts.iter().map(|part| part.window).collect();
            let (carried, mut settled) = self.take_out_of_plans(&mut state, &windows);
            let roles = self.roles(&state.tracks, &carried, parts, &mut refused);
            settled.extend(state.tracks.play(id, self.now_us(), &roles));
            settled
        };
        self.gliding.notify_one();
        announce(refused, settled);
    }

    // The order is set at once, finished before this returns, and under the lock a frame holds:
    // it never lands inside a frame, and the answer to the `stats` that follows means it is done.
    // It is never issued asynchronously, because each window's place names the one before it.
    fn stack(&self, base: Window, windows: &[Window]) {
        let mut refused = Refusals::new();
        match self.admit(base) {
            Err(reason) => refused.push((base, reason)),
            Ok(()) => {
                let mut ours = Vec::with_capacity(windows.len());
                for window in windows {
                    match self.admit(*window) {
                        Ok(()) => ours.push(*window),
                        Err(reason) => refused.push((*window, reason)),
                    }
                }
                let mut between_frames = self.state();
                let order = stacked(base, &ours, &between_frames.shelves.hosts());
                if !win32::place_as_one_batch(&order) {
                    win32::place_each_in_turn(&order);
                }
                // The windows now stand above the hosts: each host goes back above its windows.
                between_frames.shelves.alone.unplaced = true;
                between_frames.shelves.owned.unplaced = true;
                between_frames.shelves.show_while_pictured();
            }
        }
        announce(refused, Vec::new());
    }

    fn release(&self, window: Window) {
        let settled = {
            let mut state = self.state();
            let mut settled = state.tracks.release(window);
            let out = state.bodies.release(window, self.now_s());
            settled.extend(self.issue_output(&mut state, out, &mut Refusals::new()));
            settled
        };
        announce(Refusals::new(), settled);
    }

    fn finish(&self) {
        let settled = {
            let mut state = self.state();
            let out = state.bodies.release_all(self.now_s());
            self.issue_output(&mut state, out, &mut Refusals::new())
        };
        announce(Refusals::new(), settled);
    }

    // A plan's windows are measured now; a window a glide or play was moving carries on from where
    // that left it, and leaves the glide or play. A window the keeper is dragging is left alone.
    // The parts are taken in the order their windows stand, the lowest first. A plan marked above
    // puts its windows at the top of the windows kept on top in that order, before the next line
    // is read; each goes back as it lands (`issue_output`).
    fn plan(&self, id: u32, above: bool, parts: &[PlanPart]) {
        let mut refused = Refusals::new();
        let mut settled = Vec::new();
        {
            let mut state = self.state();
            let mut ours = Vec::with_capacity(parts.len());
            for part in parts {
                match self.admit(part.window) {
                    Ok(()) if win32::in_the_keepers_hand(part.window) => {}
                    Ok(()) => ours.push(*part),
                    Err(reason) => refused.push((part.window, reason)),
                }
            }
            let order = win32::lowest_first(&ours.iter().map(|part| part.window).collect::<Vec<_>>());
            ours.sort_by_key(|part| order.iter().position(|window| *window == part.window));
            let State { tracks, bodies, .. } = &mut *state;
            let mut carried = |window: Window| {
                let standing = tracks.standing(window)?;
                let sizing = tracks.sizing(window);
                settled.extend(tracks.release(window));
                Some((standing, sizing))
            };
            let mut shown = win32::is_visible;
            let missing = bodies.plan(id, self.now_s(), &ours, &mut measure, &mut carried, &mut shown);
            if above {
                let raised: Vec<Window> =
                    ours.iter().map(|part| part.window).filter(|window| !missing.contains(window)).collect();
                let State { lifted, shelves, .. } = &mut *state;
                lifted.raise(&raised, &mut SystemBands { shelves });
            }
            refused.extend(missing.into_iter().map(|window| (window, Reason::NoSuchWindow)));
            settled.extend(state.bodies.settled_now());
        }
        self.gliding.notify_one();
        announce(refused, settled);
    }

    fn gesture(&self, id: u32, moves: &[SmallMove]) {
        let mut refused = Refusals::new();
        let mut settled = Vec::new();
        {
            let mut state = self.state();
            let mut ours = Vec::with_capacity(moves.len());
            for small in moves {
                match self.admit(small.window) {
                    Ok(()) => ours.push(*small),
                    Err(reason) => refused.push((small.window, reason)),
                }
            }
            // A window a glide or play is moving leaves it and is held here, where it stands.
            let windows: Vec<Window> = ours.iter().map(|small| small.window).collect();
            for window in &windows {
                settled.extend(state.tracks.release(*window));
            }
            let missing = state.bodies.gesture(id, self.now_s(), &ours, &mut measure);
            refused.extend(missing.into_iter().map(|window| (window, Reason::NoSuchWindow)));
            settled.extend(state.bodies.settled_now());
        }
        self.gliding.notify_one();
        announce(refused, settled);
    }

    fn report_facts(&self) {
        let facts = self.state().facts.take(win32::composed_frames());
        emit(&Event::Facts(facts));
    }

    fn painted(&self, window: Window, size: Size) {
        let now = self.now_s();
        self.state().bodies.painted(window, size, now);
    }

    // Windows a plan or a small move holds are taken out of it for a glide or play, stopped as
    // `release` stops them, and carry on from where they stand.
    fn take_out_of_plans(
        &self,
        state: &mut State,
        windows: &[Window],
    ) -> (Vec<(Window, Standing, Sizing)>, Vec<u32>) {
        let mut carried = Vec::new();
        let mut settled = Vec::new();
        for window in windows {
            if let Some((held, out)) = state.bodies.take_out(*window, self.now_s()) {
                settled.extend(self.issue_output(state, out, &mut Refusals::new()));
                if let Some((standing, sizing)) = held {
                    carried.push((*window, standing, sizing));
                }
            }
        }
        (carried, settled)
    }

    fn border(&self, window: Window, paint: Paint) {
        let painted =
            self.admit(window).and_then(|()| win32::set_border(window, paint).map_err(Reason::BorderFailed));
        if let Err(reason) = painted {
            emit(&Event::Refused { window: Some(window), reason });
        }
    }

    fn report_stats(&self) {
        let report = self.state().stats.take();
        emit(&Event::Stats(report));
    }

    fn keep_pace(&self) {
        loop {
            self.park_until_gliding();
            self.state().facts.began(win32::composed_frames());
            let refresh_us = win32::refresh_period_us().unwrap_or(FALLBACK_REFRESH_US);
            let mut previous_us = None;
            while self.is_gliding() {
                self.wait_for_refresh(previous_us);
                let now_us = self.now_us();
                self.frame(now_us, previous_us.map(|previous| (now_us - previous, refresh_us)));
                previous_us = Some(now_us);
            }
        }
    }

    fn park_until_gliding(&self) {
        let mut state = self.state();
        while state.is_idle() {
            state = self.gliding.wait(state).unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn is_gliding(&self) -> bool {
        !self.state().is_idle()
    }

    fn wait_for_refresh(&self, previous_us: Option<u64>) {
        let composed = win32::wait_for_composition();
        if !waited_a_refresh(composed, previous_us.map(|previous| self.now_us() - previous)) {
            thread::sleep(FALLBACK_REFRESH);
        }
    }

    fn frame(&self, now_us: u64, waited: Option<(u64, u64)>) {
        let mut refused = Refusals::new();
        let settled = {
            let mut state = self.state();
            let Frame { moves, mut settled } = state.tracks.frame(now_us);
            let moves = self.still_ours(moves, &mut state.tracks, &mut refused, &mut settled);
            if let Some((interval_us, refresh_us)) = waited {
                state.stats.waited(interval_us, refresh_us);
                state.facts.waited(interval_us, refresh_us);
            }
            let issuing = Instant::now();
            let out = {
                let State { bodies, shelves, .. } = &mut *state;
                let mut make_picture = |window: Window| shelves.make_picture(window);
                bodies.frame(now_us as f64 / 1_000_000.0, &mut make_picture)
            };
            let windows = moves.len() + out.placed.len() + out.alphas.len() + out.dimmed.len();
            let pictured = out.pictured.len();
            let drawn = if state.tracing { drawn_in(&out) } else { Drawn::default() };
            if !moves.is_empty() {
                self.issue.apply(&placed(&moves));
            }
            settled.extend(self.issue_output(&mut state, out, &mut refused));
            if windows + pictured + drawn.gone.len() > 0 {
                let took = micros(issuing.elapsed());
                state.stats.issued(took);
                let late = waited.map_or(0, |(interval_us, refresh_us)| {
                    crate::stats::missed_refreshes(interval_us, refresh_us)
                });
                state.facts.issued(took, pictured as u64);
                if state.tracing {
                    let frame = FrameFacts {
                        qpc_us: win32::counter_us(),
                        gap_us: waited.map_or(0, |(interval_us, _)| interval_us),
                        issue_us: took,
                        windows: windows as u32,
                        pictures: pictured as u32,
                        late,
                        composed: win32::composed_frames(),
                        drawn: drawn.rects,
                        gone: drawn.gone,
                    };
                    emit(&Event::Frame(frame));
                }
            }
            settled
        };
        announce(refused, settled);
    }

    // Issues what version 2 says for a frame, in an order that never shows a window where its
    // picture is not: pictures first (so a picture is up before the window it stands in for is
    // hidden), then the opacities that fall, then every window's place in one batch (a window
    // hidden under its picture is placed without waiting for it, since nobody sees it land),
    // then the opacities that rise. Windows no longer the parent's are let go. Returns the plans
    // now settled.
    fn issue_output(&self, state: &mut State, out: Output, refused: &mut Refusals) -> Vec<u32> {
        let Output { placed: places, dimmed, alphas, pictured, dropped, fallbacks, mut settled, landed } =
            out;
        for (window, reason) in fallbacks {
            emit(&Event::InPlace { window, reason });
        }
        let mut gone = Vec::new();
        let (mut seen, mut unseen) = (Vec::new(), Vec::new());
        for place in places {
            match self.admit(place.window) {
                Ok(()) => {
                    let placement =
                        Placement { window: place.window, to: Some(place.to), size: place.size, after: None };
                    if place.unseen { unseen.push(placement) } else { seen.push(placement) }
                }
                Err(reason) => gone.push((place.window, reason)),
            }
        }
        let ours =
            |window: Window| gone.iter().all(|(lost, _)| *lost != window) && self.admit(window).is_ok();
        for window in &dropped {
            state.shelves.take_away(*window);
        }
        state.shelves.show_while_pictured();
        for drawn in &pictured {
            state.shelves.draw(drawn);
        }
        for (window, alpha) in dimmed {
            if ours(window) {
                win32::set_opacity(window, alpha);
            }
        }
        if !seen.is_empty() {
            self.issue.apply(&seen);
        }
        win32::place_each_async(&unseen);
        for (window, alpha) in alphas {
            if ours(window) {
                win32::set_opacity(window, alpha);
            }
        }
        // Windows of an act marked above that have landed go back among the ordinary windows; one
        // no longer the parent's is only forgotten. A window never raised costs nothing here.
        let raised: Vec<Window> = landed.into_iter().filter(|window| state.lifted.holds(*window)).collect();
        if !raised.is_empty() {
            let (back, lost): (Vec<Window>, Vec<Window>) =
                raised.into_iter().partition(|window| ours(*window));
            let State { lifted, shelves, .. } = &mut *state;
            for window in lost {
                lifted.forget(window, &mut SystemBands { shelves });
            }
            lifted.land(&back, &mut SystemBands { shelves });
        }
        for (window, reason) in gone {
            refused.push((window, reason));
            let out = state.bodies.release(window, self.now_s());
            state.shelves.take_away(window);
            settled.extend(out.settled);
            if state.lifted.holds(window) {
                let State { lifted, shelves, .. } = &mut *state;
                lifted.forget(window, &mut SystemBands { shelves });
            }
        }
        state.shelves.show_while_pictured();
        settled
    }

    fn legs(
        &self,
        tracks: &Tracks,
        carried: &[(Window, Standing, Sizing)],
        targets: &[Target],
        refused: &mut Refusals,
    ) -> Vec<Leg> {
        let mut legs = Vec::with_capacity(targets.len());
        for target in targets {
            let from_plan = carried
                .iter()
                .find(|(window, ..)| *window == target.window)
                .map(|(_, standing, _)| *standing);
            match self.leg(tracks, target, from_plan) {
                Ok(leg) => legs.push(leg),
                Err(reason) => refused.push((target.window, reason)),
            }
        }
        legs
    }

    fn leg(&self, tracks: &Tracks, target: &Target, from_plan: Option<Standing>) -> Result<Leg, Reason> {
        let window = target.window;
        self.admit(window)?;
        let standing = from_plan.or_else(|| tracks.standing(window)).or_else(|| standing_as_told(target));
        let Standing { at, window_offset } = standing.ok_or(Reason::NoSuchWindow)?;
        Ok(Leg { window, from: at, to: target.to, window_offset })
    }

    fn roles(
        &self,
        tracks: &Tracks,
        carried: &[(Window, Standing, Sizing)],
        parts: &[Part],
        refused: &mut Refusals,
    ) -> Vec<Role> {
        let mut roles = Vec::with_capacity(parts.len());
        for part in parts {
            let from_plan = carried
                .iter()
                .find(|(window, ..)| *window == part.window)
                .map(|(_, standing, sizing)| (*standing, *sizing));
            match self.role(tracks, part, from_plan) {
                Ok(role) => roles.push(role),
                Err(reason) => refused.push((part.window, reason)),
            }
        }
        roles
    }

    // A window already in a play carries on from where that play has brought it, with the frame
    // measured then; any other is measured against what its owner says about it now.
    fn role(
        &self,
        tracks: &Tracks,
        part: &Part,
        from_plan: Option<(Standing, Sizing)>,
    ) -> Result<Role, Reason> {
        let window = part.window;
        self.admit(window)?;
        let frame = win32::frame(window).ok_or(Reason::NoSuchWindow)?;
        let told = Standing { at: part.at.origin, window_offset: frame.origin - part.at.origin };
        let Standing { at, window_offset } =
            from_plan.map(|(standing, _)| standing).or_else(|| tracks.standing(window)).unwrap_or(told);
        let sizing = from_plan.map(|(_, sizing)| sizing).or_else(|| tracks.sizing(window));
        let resize = (sizing.is_some() || part.at.size != part.to.size).then(|| {
            let told = Sizing { size: part.at.size, window_offset: frame.size - part.at.size };
            let Sizing { size, window_offset } = sizing.unwrap_or(told);
            Resize { from: size, to: part.to.size, window_offset, at_once: part.size_at_once }
        });
        let leg = Leg { window, from: at, to: part.to.origin, window_offset };
        Ok(Role { leg, resize, delay_ms: part.delay_ms, duration_ms: part.duration_ms })
    }

    fn still_ours(
        &self,
        moves: Vec<Move>,
        tracks: &mut Tracks,
        refused: &mut Refusals,
        settled: &mut Vec<u32>,
    ) -> Vec<Move> {
        let mut ours = Vec::with_capacity(moves.len());
        for step in moves {
            match self.admit(step.window) {
                Ok(()) => ours.push(step),
                Err(reason) => {
                    refused.push((step.window, reason));
                    settled.extend(tracks.release(step.window));
                }
            }
        }
        ours
    }

    fn admit(&self, window: Window) -> Result<(), Reason> {
        match win32::owner_pid(window) {
            None => Err(Reason::NoSuchWindow),
            Some(owner) if owner != self.parent_pid => Err(Reason::NotParentWindow),
            Some(_) if !win32::is_top_level(window) => Err(Reason::NotTopLevel),
            Some(_) => Ok(()),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn now_us(&self) -> u64 {
        micros(self.started.elapsed())
    }

    fn now_s(&self) -> f64 {
        self.now_us() as f64 / 1_000_000.0
    }
}

fn measure(window: Window) -> Option<Measured> {
    Some(Measured {
        frame: win32::frame(window)?,
        client: win32::client_on_screen(window)?,
        scale: win32::scale_of(window),
        alpha: win32::opacity(window),
    })
}

// What a frame drew, for the trace: where each picture it changed stands and how opaque it is,
// and the pictures it took away.
#[derive(Default)]
struct Drawn {
    rects: Vec<(Window, Rect, u8)>,
    gone: Vec<Window>,
}

fn drawn_in(out: &Output) -> Drawn {
    Drawn {
        rects: out.pictured.iter().map(|drawn| (drawn.window, drawn.rect, drawn.opacity)).collect(),
        gone: out.dropped.clone(),
    }
}

fn announce(refused: Refusals, settled: Vec<u32>) {
    for (window, reason) in refused {
        emit(&Event::Refused { window: Some(window), reason });
    }
    for id in settled {
        emit(&Event::Settled { id });
    }
}

fn placed(moves: &[Move]) -> Vec<Placement> {
    let placement =
        |step: &Move| Placement { window: step.window, to: Some(step.to), size: step.size, after: None };
    moves.iter().map(placement).collect()
}

// From the top down: the highest window goes under whatever already stands above the base and is
// not being stacked (nor one of the mover's own hosts), and each of the others goes directly
// under the one before it.
fn stacked(base: Window, bottom_to_top: &[Window], hosts: &[Window]) -> Vec<Placement> {
    let skipping: Vec<Window> = bottom_to_top.iter().chain(hosts).copied().collect();
    let mut after = win32::nearest_above(base, &skipping).map_or(After::Top, After::Window);
    let mut placements = Vec::with_capacity(bottom_to_top.len());
    for window in bottom_to_top.iter().rev() {
        placements.push(Placement { window: *window, to: None, size: None, after: Some(after) });
        after = After::Window(*window);
    }
    placements
}

fn standing_as_told(target: &Target) -> Option<Standing> {
    let corner = win32::corner(target.window)?;
    Some(Standing { at: target.at, window_offset: corner - target.at })
}

// Nothing guarantees that DwmFlush blocks: it fails without composition, and a call that
// returned without waiting would turn a glide into a busy loop.
fn waited_a_refresh(composed: bool, since_previous_us: Option<u64>) -> bool {
    composed && since_previous_us.is_none_or(|waited_us| waited_us >= FASTEST_REFRESH_US)
}

fn micros(time: Duration) -> u64 {
    u64::try_from(time.as_micros()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: i32, y: i32, width: i32, height: i32) -> Rect {
        Rect { origin: Point { x, y }, size: Size { width, height } }
    }

    #[test]
    fn a_page_is_cut_off_where_it_has_not_drawn_itself_and_a_window_keeps_its_title_bar() {
        let size = |width, height| Size { width, height };
        // A pane: its client area only, never stretched past what its page has drawn.
        let pane = Pictured {
            window: Window(1),
            rect: at(100, 50, 800, 600),
            shown: Shown::Own { page: size(700, 650), inset: Point { x: 0, y: 0 } },
            opacity: 255,
        };
        assert_eq!(
            piece_of(&pane),
            Piece { rect: at(100, 50, 700, 600), source: Some(at(0, 0, 700, 600)), client_only: true }
        );
        // The console: its title bar (64 pixels over its client area, which stands 16 in from the
        // edge of its frame) comes with it, counted from the window's own corner.
        let console =
            Pictured { shown: Shown::Own { page: size(900, 700), inset: Point { x: 16, y: 64 } }, ..pane };
        assert_eq!(
            piece_of(&console),
            Piece { rect: at(100, -14, 800, 664), source: Some(at(16, 0, 800, 664)), client_only: false }
        );
        // A picture of all of a window, or a part of it, is scaled to the rect.
        let whole = Pictured { shown: Shown::Whole, ..pane };
        assert_eq!(piece_of(&whole), Piece { rect: at(100, 50, 800, 600), source: None, client_only: true });
        let part = Pictured { shown: Shown::Part(size(300, 200)), ..pane };
        assert_eq!(piece_of(&part).source, Some(at(0, 0, 300, 200)));
    }

    #[test]
    fn names_both_ways_of_issuing_moves() {
        assert_eq!(Issue::named("async"), Some(Issue::Async));
        assert_eq!(Issue::named("defer"), Some(Issue::Defer));
        assert_eq!(Issue::named("sync"), None);
    }

    #[test]
    fn trusts_a_wait_that_lasted_about_a_refresh() {
        assert!(waited_a_refresh(true, None));
        assert!(waited_a_refresh(true, Some(16_600)));
        assert!(waited_a_refresh(true, Some(4_100)));
    }

    #[test]
    fn falls_back_to_sleeping_when_the_compositor_does_not_pace() {
        assert!(!waited_a_refresh(false, Some(16_600)));
        assert!(!waited_a_refresh(false, None));
        assert!(!waited_a_refresh(true, Some(40)));
    }
}
