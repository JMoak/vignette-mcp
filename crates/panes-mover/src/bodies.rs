//! Windows under version 2: each travels on springs, shows and leaves with opacity and, where it
//! is drawn scaled, a picture standing in for it, and may make a small move laid over wherever it
//! is. Nothing here calls the system: the desk measures windows, makes pictures when asked, and
//! issues what a frame says.
//!
//! Times are seconds on the mover's clock. Rects named "belief" are in the app's own terms (what
//! it says a window's frame is); the window's real frame is the belief plus offsets measured once
//! when the mover took the window, and a picture covers the real window's client area.
//!
//! A window already showing that changes size is moved as a picture too: sizing a real window
//! makes its page lay out again and costs the mover milliseconds a frame, while a picture is
//! rescaled for almost nothing. Its picture is put exactly over it, the window is hidden under
//! the picture and given its new place and size at once, unseen, and the picture travels; at
//! rest the window comes back under it as after an arrival. The windows of a plan that only
//! travel go as pictures beside it, so the whole group moves on one mechanism.

use crate::moves::{Name, Shift};
use crate::protocol::{Arrival, Fallback, Leaving, Move, PlanPart, Showing};
use crate::screen::{Point, Rect, Size, Sizing, Standing, Window};
use crate::spring::{Feel, Ramp, Spring};

/// The real window's opacity comes up under its picture over this long, then the picture fades
/// out over `PICTURE_FADE_S`: the shadow and rounded corners only the real window has arrive
/// gently instead of on one refresh.
pub const REVEAL_S: f64 = 0.05;
pub const PICTURE_FADE_S: f64 = 0.05;
pub const OVERLAY_IN_S: f64 = 0.034;
/// How far, in the app's units, an in-place fallback lifts or sinks a window.
pub const FALLBACK_LIFT: f64 = 22.0;
/// A fold's fade starts this far into its travel, as in the study.
pub const FOLD_FADE_AT: f64 = 0.45;
const RESIDUE_S: f64 = 0.12;
const SMALLEST_PICTURE: f64 = 0.05;
/// A page that has not said it drew itself at the size its window was given is taken to have
/// after this long without word.
pub const PAINT_PATIENCE_S: f64 = 0.3;
/// A window given its final size at rest is placed before it comes back under its picture.
const SIZED_S: f64 = 0.034;
/// A window travelling as itself is sized along with its frame, so its page lays itself out as
/// the frame changes instead of once at rest. Where it grows it is sized this far ahead of its
/// frame, so its page has drawn itself there by the time the frame arrives.
pub const LEAD_S: f64 = 0.05;
/// It is sized again once its frame has gone this far (pixels) from the size it was last given.
const STEP_PX: f64 = 6.0;
/// Where it shrinks it takes its final size once its frame is this close (pixels) to it.
const FINAL_PX: f64 = 3.0;
/// A plan that makes a window larger (and smaller in no direction) waits for that window's page
/// to draw itself larger before anything of the plan moves (`Gate`), but never longer than this.
/// Seen on the real display (polish, 2026-12-04), a wait of two frames before the whole plan
/// moves reads better than a window that sets off and then grows: its far edge would slide with
/// it and come back.
const HOLD_PATIENCE_S: f64 = 0.15;

/// What the desk measured about a window when the mover first took it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Measured {
    pub frame: Rect,
    pub client: Rect,
    pub scale: f64,
    pub alpha: u8,
}

/// One window's change for a frame. A size is given only when it changed. An unseen window is
/// hidden under its picture: it may be placed without waiting for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placed {
    pub window: Window,
    pub to: Point,
    pub size: Option<Size>,
    pub unseen: bool,
}

/// A picture to draw: where its window's client area is shown, how opaque, and what of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pictured {
    pub window: Window,
    pub rect: Rect,
    pub shown: Shown,
    pub opacity: u8,
}

/// What of a window's page a picture shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shown {
    /// All of its client area, scaled to the rect.
    Whole,
    /// This much of its client area from the top left corner, scaled to the rect.
    Part(Size),
    /// Its page at its own size from the top left corner, as far as the page has drawn itself
    /// (`page`): never stretched. Where the rect reaches beyond it, the page's last drawn column
    /// and row are drawn out to fill it, as a window's edge is while its page catches up. A
    /// window with a title bar of its own (its client area stands `inset` into its frame) is
    /// shown with its title bar.
    Own { page: Size, inset: Point },
}

/// What a frame changes. Opacities that fall (`dimmed`) are issued after the pictures and before
/// any place, and those that rise (`alphas`) after every place, so a window is never seen moving
/// out from under its picture or at a place it has not reached.
#[derive(Debug, Default, PartialEq)]
pub struct Output {
    pub placed: Vec<Placed>,
    pub dimmed: Vec<(Window, u8)>,
    pub alphas: Vec<(Window, u8)>,
    pub pictured: Vec<Pictured>,
    pub dropped: Vec<Window>,
    pub fallbacks: Vec<(Window, Fallback)>,
    pub settled: Vec<u32>,
    /// Windows whose part in a plan has ended this frame: at rest, its picture handed over and its
    /// fade done, or stopped by `release`, a glide or play, or the mover's end.
    pub landed: Vec<Window>,
}

#[derive(Default)]
pub struct Bodies {
    bodies: Vec<Body>,
    open: Vec<u32>,
    gates: Vec<Gate>,
}

/// A plan that waits to set off until the pages of the windows it makes larger have drawn
/// themselves larger, so each of those windows moves and grows as one from its first frame, and
/// the rest of the plan keeps its timing with them.
struct Gate {
    plan: u32,
    read_at: f64,
    until: f64,
}

/// Makes a picture of a window, or says why it cannot.
pub type PictureMaker<'a> = dyn FnMut(Window) -> Result<(), Fallback> + 'a;

impl Bodies {
    pub fn is_idle(&self) -> bool {
        self.bodies.is_empty() && self.open.is_empty()
    }

    /// A plan: each part is queued on its window and starts at its own time; a window already
    /// moving keeps moving until then and sets off from where it is, as fast as it is going.
    /// `measure` is asked about windows the mover does not hold yet, `shown` whether each window
    /// is on the screen at all. Parts come in the order their windows stand, the lowest first,
    /// and the windows' pictures are made in that order, so they overlap as the windows do.
    pub fn plan(
        &mut self,
        id: u32,
        now: f64,
        parts: &[PlanPart],
        measure: &mut dyn FnMut(Window) -> Option<Measured>,
        taken: &mut dyn FnMut(Window) -> Option<(Standing, Option<Sizing>)>,
        shown: &mut dyn FnMut(Window) -> bool,
    ) -> Vec<Window> {
        let mut missing = Vec::new();
        // The windows of a plan that only travel go as pictures when another of its windows changes
        // size: the group moves on one mechanism, in step, for a quarter of what moving the real
        // windows costs (measured in a stand-in, 2026-12-04: 0.5 ms a frame against 2.0).
        let ride = parts.iter().any(changes_size);
        let gate = parts.iter().any(|part| only_grows(part) || arrives(part)).then(|| {
            self.gates.push(Gate { plan: id, read_at: now, until: now + HOLD_PATIENCE_S });
            id
        });
        for part in parts {
            let index = match self.index_of(part.window) {
                Some(index) => index,
                None => match measure(part.window) {
                    Some(measured) => {
                        let carried = taken(part.window);
                        self.bodies.push(Body::new(part.window, part.at, measured, carried));
                        self.bodies.len() - 1
                    }
                    None => {
                        missing.push(part.window);
                        continue;
                    }
                },
            };
            let mut body = self.bodies.remove(index);
            if !body.told {
                body.take_belief(part.at);
            }
            let start = now + f64::from(part.after_ms) / 1000.0;
            let shown = shown(part.window);
            let prepare = gate.is_some() && shown && only_grows(part);
            // An arriving window is never shown before its page has drawn itself: the plan waits
            // for word that it has (`painted`), as long as it waits for a window that grows.
            let awaits_paint = gate.is_some() && arrives(part);
            if awaits_paint {
                body.page_painted = false;
            }
            body.pending = Some(Pending {
                start,
                part: *part,
                ride,
                shown,
                gate,
                prepare,
                prepared: false,
                awaits_paint,
            });
            body.motion_run = Some(id);
            self.bodies.push(body);
        }
        self.open.push(id);
        missing
    }

    /// Small moves: each laid over its window from its own start.
    pub fn gesture(
        &mut self,
        id: u32,
        now: f64,
        moves: &[Move],
        measure: &mut dyn FnMut(Window) -> Option<Measured>,
    ) -> Vec<Window> {
        let mut missing = Vec::new();
        for small in moves {
            let index = match self.index_of(small.window) {
                Some(index) => index,
                None => match measure(small.window) {
                    Some(measured) => {
                        let mut body = Body::new(small.window, measured.frame, measured, None);
                        body.told = false;
                        self.bodies.push(body);
                        self.bodies.len() - 1
                    }
                    None => {
                        missing.push(small.window);
                        continue;
                    }
                },
            };
            let body = &mut self.bodies[index];
            let start = now + f64::from(small.after_ms) / 1000.0;
            // A move for a window whose plan waits for its pages waits with it, so it plays where
            // the app timed it on the window's way.
            let gate = body.pending.as_ref().and_then(|pending| pending.gate);
            body.queued_small = Some(QueuedSmall { start, small: *small, gate });
            body.small_run = Some(id);
        }
        self.open.push(id);
        missing
    }

    /// Stops a window where it is: its fade ends at the value it was going to, any picture is
    /// taken away and the real window left showing as its part meant, its small move dropped.
    pub fn release(&mut self, window: Window, now: f64) -> Output {
        let mut out = Output::default();
        if let Some(index) = self.index_of(window) {
            let mut body = self.bodies.remove(index);
            body.finish(now, &mut out);
        }
        self.settle_unreferenced(&mut out);
        out
    }

    /// A window's page has drawn itself at this client size (pixels): a picture waiting to grow
    /// over it goes on, and a plan waiting for an arriving window's first paint may set off.
    pub fn painted(&mut self, window: Window, size: Size, now: f64) {
        if let Some(index) = self.index_of(window) {
            self.bodies[index].painted(now, size);
        }
    }

    pub fn release_all(&mut self, now: f64) -> Output {
        let mut out = Output::default();
        for mut body in std::mem::take(&mut self.bodies) {
            body.finish(now, &mut out);
        }
        self.settle_unreferenced(&mut out);
        out
    }

    /// Hands a window over to version 1: it is stopped as by `release`, and its standing (and
    /// size) are given so that a glide or play carries on from where it is.
    /// A window that only a small move held has no belief of the app's to carry, and is measured
    /// afresh by the glide or play.
    pub fn take_out(&mut self, window: Window, now: f64) -> Option<(Option<(Standing, Sizing)>, Output)> {
        let index = self.index_of(window)?;
        let mut body = self.bodies.remove(index);
        let mut out = Output::default();
        body.finish(now, &mut out);
        self.settle_unreferenced(&mut out);
        let at = Point { x: round(body.x.value(now)), y: round(body.y.value(now)) };
        let size = Size { width: round(body.w.value(now)), height: round(body.h.value(now)) };
        let carried = body.told.then_some((
            Standing { at, window_offset: body.offset },
            Sizing { size, window_offset: body.size_offset },
        ));
        Some((carried, out))
    }

    pub fn frame(&mut self, now: f64, make_picture: &mut PictureMaker) -> Output {
        let mut out = Output::default();
        self.open_gates(now);
        for body in &mut self.bodies {
            body.advance(now, make_picture, &mut out);
        }
        self.bodies.retain(|body| !body.is_idle());
        self.settle_unreferenced(&mut out);
        out
    }

    /// Plans and moves that no window holds any longer, settled now (a plan none of whose windows
    /// could be taken settles at once).
    pub fn settled_now(&mut self) -> Vec<u32> {
        let mut out = Output::default();
        self.settle_unreferenced(&mut out);
        out.settled
    }

    // A plan held for its growing windows sets off once each of their pages has drawn itself at the
    // size it was given (or in time), every part as much later as it waited.
    fn open_gates(&mut self, now: f64) {
        let bodies = &mut self.bodies;
        self.gates.retain(|gate| {
            let waiting = |body: &&mut Body| {
                body.pending.as_ref().is_some_and(|pending| pending.gate == Some(gate.plan))
            };
            let ready = bodies.iter_mut().filter(waiting).all(|body| body.ready_to_grow());
            if !ready && now < gate.until {
                return true;
            }
            for body in bodies.iter_mut() {
                if let Some(pending) = body.pending.as_mut().filter(|pending| pending.gate == Some(gate.plan))
                {
                    pending.start += now - gate.read_at;
                    pending.gate = None;
                }
                if let Some(queued) =
                    body.queued_small.as_mut().filter(|queued| queued.gate == Some(gate.plan))
                {
                    queued.start += now - gate.read_at;
                    queued.gate = None;
                }
            }
            false
        });
    }

    fn index_of(&self, window: Window) -> Option<usize> {
        self.bodies.iter().position(|body| body.window == window)
    }

    fn settle_unreferenced(&mut self, out: &mut Output) {
        let bodies = &self.bodies;
        let referenced =
            |id: &u32| bodies.iter().any(|body| body.motion_run == Some(*id) || body.small_run == Some(*id));
        let (open, settled): (Vec<u32>, Vec<u32>) = self.open.iter().partition(|id| referenced(id));
        self.open = open;
        out.settled.extend(settled);
    }
}

struct Pending {
    start: f64,
    part: PlanPart,
    // Whether it goes as a picture when it only travels: another window of its plan changes size.
    ride: bool,
    // Whether the window was on the screen when the plan was read: a hidden window's picture is
    // blank.
    shown: bool,
    // The plan it waits for, and whether its own window is one the plan waits on (it grows), and
    // has been given its first larger size, unseen, under its picture.
    gate: Option<u32>,
    prepare: bool,
    prepared: bool,
    // Whether its plan waits for its page to say it has drawn itself (it arrives).
    awaits_paint: bool,
}

// The rest of a part that stops on the way: where it goes on to, when, and how.
struct Then {
    at: f64,
    to: Rect,
    feel: Feel,
    size_now: bool,
}

struct QueuedSmall {
    start: f64,
    small: Move,
    gate: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Role {
    /// Arriving, or travelling as a picture: the real window waits hidden at its seat; once the
    /// picture is there, the real window comes up under it to `reveal_to`, then the picture fades.
    StandIn { revealing: bool, reveal_to: f64 },
    /// Leaving: the real window is hidden; the picture travels and fades.
    Leaving,
    /// A swell over the real window, which stays showing and keeps the pointer.
    Overlay { ending: bool },
}

struct Picture {
    cx: Spring,
    cy: Spring,
    w: Spring,
    h: Spring,
    opacity: Ramp,
    role: Role,
    // An arriving window sent to a seat of another size keeps the size it arrives at, so its page
    // is never resized under its scaled picture; once it has arrived it goes on to this seat as a
    // picture of itself.
    then_size: Option<(Rect, Feel)>,
    // For a window travelling as itself: its page, shown at its own size.
    content: Option<Content>,
    issued: Option<(Rect, Shown, u8)>,
}

/// What the picture of a window travelling as itself knows of the window's page. A page needs a
/// few frames to draw itself after its window is resized, and until then shows what it showed
/// before, cut off or with nothing beyond. So the picture never stretches the page: it shows it
/// at its own size from its top left corner, within the frame the picture travels in, and never
/// beyond what the page has drawn. The hidden window is sized along with that frame, so the page
/// lays itself out again as the frame changes, a little behind it, as a window's page does while
/// it is resized by hand: where it shrinks it is never made smaller than the frame (the page is
/// only cut off by it); where it grows it is sized a little ahead of the frame, and the frame
/// waits to grow that way until the page has drawn itself larger than the frame.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Content {
    // The client size the window has been given, and the size its page last said it drew itself
    // at; the page is real inside both.
    size: (f64, f64),
    drawn: (f64, f64),
    // Since when the window has had more room than its page has drawn.
    grew_at: f64,
    // When its size last changed.
    sized_at: f64,
    // A width and a height the frame waits to grow to.
    waiting: [Option<Waiting>; 2],
    // Leaving, it keeps showing this much of its page, scaled to wherever it goes.
    kept: Option<(f64, f64)>,
}

/// A side of a frame waiting for its page: where its near edge goes, how far it reaches, on what
/// spring, and the spring it would be on had it set off, by which the window is sized meanwhile.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Waiting {
    edge: f64,
    extent: f64,
    feel: Feel,
    ahead: Spring,
}

impl Content {
    fn new(size: (f64, f64), now: f64) -> Content {
        Content {
            size,
            drawn: size,
            grew_at: now,
            sized_at: f64::NEG_INFINITY,
            waiting: [None, None],
            kept: None,
        }
    }

    fn real(&self) -> (f64, f64) {
        (self.size.0.min(self.drawn.0), self.size.1.min(self.drawn.1))
    }

    fn behind(&self) -> bool {
        self.drawn.0 < self.size.0 - 0.5 || self.drawn.1 < self.size.1 - 0.5
    }

    // Whether the page has drawn itself at the size it was given, as far as anyone can tell.
    fn caught_up(&self, now: f64) -> bool {
        let near = |drawn: f64, given: f64| (drawn - given).abs() <= 2.0;
        (near(self.drawn.0, self.size.0) && near(self.drawn.1, self.size.1))
            || now >= self.sized_at + PAINT_PATIENCE_S
    }

    // Gives the window a size of its own, unseen, while its picture stands still.
    fn give(&mut self, now: f64, size: (f64, f64)) {
        if size == self.size {
            return;
        }
        let was_behind = self.behind();
        self.size = size;
        self.sized_at = now;
        if self.behind() && !was_behind {
            self.grew_at = now;
        }
    }

    // The window is sized along with the frame the picture travels in, a dimension at a time:
    // toward a smaller size never below where the frame is now, and its final size once the
    // frame is all but there; toward a larger one as far as the frame will be a little ahead (or,
    // for a side still waiting, as far as it would be had it set off).
    fn follow(&mut self, now: f64, frame: [Spring; 2]) {
        let mut next = self.size;
        for (at, spring) in frame.iter().enumerate() {
            let spring = self.waiting[at].map_or(*spring, |waiting| waiting.ahead);
            let given = if at == 0 { self.size.0 } else { self.size.1 };
            let target = spring.target();
            let wanted = if target > given + 0.5 {
                spring.value(now + LEAD_S).max(spring.value(now)).ceil().clamp(given, target)
            } else if target < given - 0.5 {
                let there = spring.value(now);
                if there - target <= FINAL_PX { target } else { there.ceil().clamp(target, given) }
            } else {
                continue;
            };
            if (wanted - given).abs() >= STEP_PX || (wanted == target && wanted != given) {
                if at == 0 {
                    next.0 = wanted;
                } else {
                    next.1 = wanted;
                }
            }
        }
        self.give(now, next);
    }
}

impl Picture {
    // The client rect it is on its way to: left, top, width, height.
    fn aimed_at(&self) -> (f64, f64, f64, f64) {
        let (width, height) = (self.w.target(), self.h.target());
        let waiting = self.content.map_or([None, None], |content| content.waiting);
        (
            self.cx.target() - width / 2.0,
            self.cy.target() - height / 2.0,
            waiting[0].map_or(width, |waiting| waiting.extent),
            waiting[1].map_or(height, |waiting| waiting.extent),
        )
    }

    // Where it stands now: left, top, width, height.
    fn now(&self, now: f64) -> (f64, f64, f64, f64) {
        let (width, height) = (self.w.value(now), self.h.value(now));
        (self.cx.value(now) - width / 2.0, self.cy.value(now) - height / 2.0, width, height)
    }

    // A side waiting for its page goes on from where it is once the page has drawn itself larger
    // than the frame there (or is taken to have, in time).
    fn grow_where_drawn(&mut self, now: f64) {
        let Some(content) = &mut self.content else { return };
        let (width, height) = (self.w.value(now), self.h.value(now));
        let patient = now >= content.grew_at + PAINT_PATIENCE_S;
        for (at, (reach, drawn)) in
            [(width, content.drawn.0), (height, content.drawn.1)].into_iter().enumerate()
        {
            let Some(Waiting { edge, extent, feel, .. }) = content.waiting[at] else { continue };
            if !patient && drawn < extent.min(reach + STEP_PX) - 0.5 {
                continue;
            }
            content.waiting[at] = None;
            let (size, centre) =
                if at == 0 { (&mut self.w, &mut self.cx) } else { (&mut self.h, &mut self.cy) };
            size.aim(now, extent, feel);
            centre.aim(now, edge + extent / 2.0, feel);
        }
    }
}

struct Small {
    name: Name,
    start: f64,
    way: Option<(f64, f64)>,
    size: f64,
}

struct Residue {
    shift: Shift,
    since: f64,
}

struct Body {
    window: Window,
    // Whether its rects are the app's belief; a body a small move made holds the window's own frame.
    told: bool,
    offset: Point,
    size_offset: Size,
    inset: Point,
    inset_size: Size,
    scale: f64,
    x: Spring,
    y: Spring,
    w: Spring,
    h: Spring,
    alpha: Option<Ramp>,
    known_alpha: u8,
    pending: Option<Pending>,
    then: Option<Then>,
    // Where the real window is left when its part ends, whatever stop its picture makes first.
    seat: Option<Rect>,
    motion_run: Option<u32>,
    picture: Option<Picture>,
    queued_small: Option<QueuedSmall>,
    small: Option<Small>,
    small_run: Option<u32>,
    residue: Option<Residue>,
    issued_at: Option<Point>,
    issued_size: Option<Size>,
    issued_alpha: Option<u8>,
    // Whether its page has said it drew itself since the window was last sent to arrive.
    page_painted: bool,
}

impl Body {
    fn new(
        window: Window,
        told: Rect,
        measured: Measured,
        carried: Option<(Standing, Option<Sizing>)>,
    ) -> Body {
        let frame = measured.frame;
        let mut body = Body {
            window,
            told: true,
            offset: frame.origin - told.origin,
            size_offset: frame.size - told.size,
            inset: measured.client.origin - frame.origin,
            inset_size: measured.client.size - frame.size,
            scale: measured.scale,
            x: Spring::at_rest(f64::from(told.origin.x)),
            y: Spring::at_rest(f64::from(told.origin.y)),
            w: Spring::at_rest(f64::from(told.size.width)),
            h: Spring::at_rest(f64::from(told.size.height)),
            alpha: None,
            known_alpha: measured.alpha,
            pending: None,
            then: None,
            seat: None,
            motion_run: None,
            picture: None,
            queued_small: None,
            small: None,
            small_run: None,
            residue: None,
            issued_at: Some(frame.origin),
            issued_size: Some(frame.size),
            issued_alpha: Some(measured.alpha),
            page_painted: true,
        };
        // A window a glide or play was moving carries on from where that left it.
        if let Some((standing, sizing)) = carried {
            body.offset = standing.window_offset;
            body.x.place(f64::from(standing.at.x));
            body.y.place(f64::from(standing.at.y));
            if let Some(sizing) = sizing {
                body.size_offset = sizing.window_offset;
                body.w.place(f64::from(sizing.size.width));
                body.h.place(f64::from(sizing.size.height));
            }
        }
        body
    }

    // Takes the app's belief for a window held so far in its own frame's terms: the same motion,
    // described from where the app says the window stands.
    fn take_belief(&mut self, at: Rect) {
        let frame_at = Point { x: round(self.x.target()), y: round(self.y.target()) };
        let frame_size = Size { width: round(self.w.target()), height: round(self.h.target()) };
        let offset = frame_at - at.origin;
        let size_offset = frame_size - at.size;
        self.x = self.x.shifted(-f64::from(offset.x));
        self.y = self.y.shifted(-f64::from(offset.y));
        self.w = self.w.shifted(-f64::from(size_offset.width));
        self.h = self.h.shifted(-f64::from(size_offset.height));
        self.offset = self.offset + offset;
        self.size_offset = self.size_offset + size_offset;
        self.told = true;
    }

    fn is_idle(&self) -> bool {
        self.pending.is_none()
            && self.then.is_none()
            && self.motion_run.is_none()
            && self.picture.is_none()
            && self.queued_small.is_none()
            && self.small.is_none()
            && self.small_run.is_none()
            && self.residue.is_none()
    }

    fn belief(&self, now: f64) -> (f64, f64, f64, f64) {
        (self.x.value(now), self.y.value(now), self.w.value(now), self.h.value(now))
    }

    // The client area the real window would have with its frame at this belief.
    fn client_of(&self, x: f64, y: f64, w: f64, h: f64) -> (f64, f64, f64, f64) {
        (
            x + f64::from(self.offset.x + self.inset.x),
            y + f64::from(self.offset.y + self.inset.y),
            w + f64::from(self.size_offset.width + self.inset_size.width),
            h + f64::from(self.size_offset.height + self.inset_size.height),
        )
    }

    fn alpha_now(&self, now: f64) -> f64 {
        self.alpha.map_or(f64::from(self.known_alpha) / 255.0, |ramp| ramp.value(now))
    }

    fn set_alpha(&mut self, now: f64, to: f64, over: f64) {
        let mut ramp = self.alpha.unwrap_or(Ramp::at(self.alpha_now(now)));
        ramp.aim(now, to, over);
        self.alpha = Some(ramp);
    }

    fn advance(&mut self, now: f64, make_picture: &mut PictureMaker, out: &mut Output) {
        if let Some(pending) = self.pending.as_mut().filter(|pending| pending.prepare && !pending.prepared) {
            pending.prepared = true;
            let part = pending.part;
            self.prepare_to_grow(now, &part, make_picture, out);
        }
        if let Some(pending) = self.pending.take_if(|pending| pending.gate.is_none() && pending.start <= now)
        {
            self.start(pending, now, make_picture, out);
        }
        if let Some(Then { at, to, feel, size_now }) = self.then.take_if(|then| then.at <= now) {
            self.travel_to(at, to, feel, size_now);
        }
        if let Some(queued) = self.queued_small.take_if(|queued| queued.gate.is_none() && queued.start <= now)
        {
            self.begin_small(queued, now, make_picture, out);
        }
        self.tend_small(now);
        self.tend_picture(now, out);
        self.issue(now, out);
        let still = self.pending.is_none()
            && self.then.is_none()
            && [self.x, self.y, self.w, self.h].iter().all(|spring| spring.is_at_rest(now))
            && self.alpha.is_none_or(|ramp| ramp.is_done(now))
            && !matches!(self.picture, Some(Picture { role: Role::StandIn { .. } | Role::Leaving, .. }));
        if still && self.motion_run.take().is_some() {
            out.landed.push(self.window);
        }
        if self.queued_small.is_none() && self.small.is_none() && !self.has_overlay() {
            self.small_run = None;
        }
    }

    fn has_overlay(&self) -> bool {
        matches!(self.picture, Some(Picture { role: Role::Overlay { .. }, .. }))
    }

    // A part sets off at its own start time, read on the spring's clock, so that when the frame
    // comes a little later the window is where it would be had it set off exactly then.
    // A window that goes as a picture sets off on the frame its picture is put up, so that frame
    // shows the picture exactly where the window stood.
    fn start(&mut self, pending: Pending, now: f64, make_picture: &mut PictureMaker, out: &mut Output) {
        let Pending { start, part, ride, shown, .. } = pending;
        let pictured = shown && self.travels_as_picture(start, &part, ride);
        let t = if pictured { now } else { start };
        let travel = Feel::new(part.travel.duration_ms, part.travel.bounce_percent);
        // With a stop on the way it travels there first and goes on at its time.
        self.then = part.via.map(|via| Then {
            at: t + seconds(via.then_ms),
            to: part.to,
            feel: via.finish_ms.map_or(travel, |finish| Feel::new(finish, part.travel.bounce_percent)),
            size_now: part.size_now,
        });
        if pictured {
            self.stand_in_where_it_is(t, make_picture, out);
        }
        self.seat = Some(part.to);
        let to = part.via.map_or(part.to, |via| via.rect);
        match part.showing {
            Showing::Kept => self.travel_to(t, to, travel, part.size_now),
            Showing::Fade { opacity_percent, duration_ms } => {
                self.travel_to(t, to, travel, part.size_now);
                let opacity = f64::from(opacity_percent) / 100.0;
                match &mut self.picture {
                    Some(Picture { role: Role::StandIn { reveal_to, .. }, .. }) => *reveal_to = opacity,
                    _ => self.set_alpha(t, opacity, seconds(duration_ms)),
                }
            }
            Showing::Arrive(arrival) => self.arrive(t, to, travel, part.size_now, arrival, make_picture, out),
            Showing::Leave(leaving) => self.leave(t, to, travel, part.size_now, leaving, make_picture, out),
        }
    }

    // A window its plan waits on (it grows) goes under its picture where it stands and is given
    // the size it will have a moment after setting off, so its page draws itself larger before
    // anything moves. A window already on the move is left to move.
    fn prepare_to_grow(
        &mut self,
        now: f64,
        part: &PlanPart,
        make_picture: &mut PictureMaker,
        out: &mut Output,
    ) {
        let resting = [self.x, self.y, self.w, self.h].iter().all(|spring| spring.is_at_rest(now));
        if !resting || !self.travels_as_picture(now, part, true) {
            return;
        }
        self.stand_in_where_it_is(now, make_picture, out);
        let (.., width, height) =
            client_rect_of(self.offset, self.size_offset, self.inset, self.inset_size, part.to);
        let feel = Feel::new(part.travel.duration_ms, part.travel.bounce_percent);
        let Some(Picture { content: Some(content), .. }) = &mut self.picture else { return };
        let ahead = |from: f64, to: f64| {
            let mut spring = Spring::at_rest(from);
            spring.aim(now, to, feel);
            spring.value(now + LEAD_S).max(from).ceil().min(to)
        };
        let first = (ahead(content.size.0, width), ahead(content.size.1, height));
        content.give(now, first);
    }

    // Whether its plan may set off as far as this window is concerned: it is not one the plan
    // waits on, or its page has drawn itself (at the size it was given).
    fn ready_to_grow(&self) -> bool {
        if self.pending.as_ref().is_some_and(|pending| pending.awaits_paint) && !self.page_painted {
            return false;
        }
        match (&self.pending, &self.picture) {
            (Some(Pending { prepare: true, prepared: false, .. }), _) => false,
            (Some(Pending { prepare: true, .. }), Some(Picture { content: Some(content), .. })) => {
                !content.behind()
            }
            _ => true,
        }
    }

    // Whether this part moves the window as a picture: it is showing, travels by itself (not
    // arriving or leaving, and not told to take its size at once), and its size changes, or it
    // moves with a group in which another window's size changes.
    fn travels_as_picture(&self, t: f64, part: &PlanPart, ride: bool) -> bool {
        let travels = matches!(part.showing, Showing::Kept | Showing::Fade { .. }) && !part.size_now;
        let free =
            matches!(self.picture.as_ref().map(|picture| picture.role), None | Some(Role::Overlay { .. }));
        let showing = self.alpha_now(t) > 0.0 && self.alpha.is_none_or(|ramp| ramp.target() > 0.0);
        if !(travels && free && showing) {
            return false;
        }
        let size = Size { width: round(self.w.target()), height: round(self.h.target()) };
        let corner = Point { x: round(self.x.target()), y: round(self.y.target()) };
        let resized = part.to.size != size || part.via.is_some_and(|via| via.rect.size != size);
        resized || (ride && part.to.origin != corner)
    }

    // Puts a picture exactly over the window where it stands, going as fast as the window goes,
    // and hides the window under it. Where no picture can be made the window travels itself.
    fn stand_in_where_it_is(&mut self, t: f64, make_picture: &mut PictureMaker, out: &mut Output) {
        if self.picture.is_none()
            && let Err(reason) = make_picture(self.window)
        {
            out.fallbacks.push((self.window, reason));
            return;
        }
        let ((x, vx), (y, vy), (w, vw), (h, vh)) =
            (self.x.state(t), self.y.state(t), self.w.state(t), self.h.state(t));
        let (cx, cy, cw, ch) = self.client_of(x, y, w, h);
        let mut opacity = Ramp::at(self.alpha_now(t));
        if let Some(ramp) = self.alpha {
            opacity.aim(t, ramp.target(), ramp.left_s(t));
        }
        let size = (f64::from(round(cw)), f64::from(round(ch)));
        self.picture = Some(Picture {
            cx: Spring::moving(t, cx + cw / 2.0, vx + vw / 2.0),
            cy: Spring::moving(t, cy + ch / 2.0, vy + vh / 2.0),
            w: Spring::moving(t, cw, vw),
            h: Spring::moving(t, ch, vh),
            opacity,
            role: Role::StandIn { revealing: false, reveal_to: opacity.target() },
            then_size: None,
            content: Some(Content::new(size, t)),
            issued: None,
        });
        self.alpha = Some(Ramp::at(0.0));
    }

    // The page of a window travelling as itself has drawn itself at this client size: the latest
    // word counts, since a page drawn smaller after its window shrank is smaller.
    fn painted(&mut self, now: f64, size: Size) {
        self.page_painted = true;
        let Some(Picture { content: Some(content), .. }) = &mut self.picture else { return };
        // A page reports its size in its own units, which can round a pixel either way.
        let reached = |drawn: f64, given: f64| if (drawn - given).abs() <= 2.0 { given } else { drawn };
        content.drawn =
            (reached(f64::from(size.width), content.size.0), reached(f64::from(size.height), content.size.1));
        // A page still drawing is given more time before it is taken to have caught up.
        if content.behind() {
            content.grew_at = now;
        }
    }

    fn travel_to(&mut self, t: f64, to: Rect, travel: Feel, size_now: bool) {
        let seat = self.seat.unwrap_or(to);
        let hidden = &mut self.alpha;
        if let Some(picture) =
            self.picture.as_mut().filter(|picture| matches!(picture.role, Role::StandIn { .. }))
        {
            // The real window is hidden; its picture follows. One already coming back under its
            // picture goes back into hiding first.
            let target = client_rect_of(self.offset, self.size_offset, self.inset, self.inset_size, to);
            if let Role::StandIn { revealing: true, reveal_to } = picture.role
                && picture.aimed_at() != target
            {
                picture.role = Role::StandIn { revealing: false, reveal_to };
                picture.opacity = Ramp::at(1.0);
                *hidden = Some(Ramp::at(0.0));
            }
            let (left, top, width, height) = target;
            let (.., now_width, now_height) = picture.now(t);
            match &mut picture.content {
                // A window travelling as itself: its frame goes straight there, and the hidden
                // window is sized along with it, frame by frame (`Content::follow`). A side that
                // grows waits where it is until the page has drawn itself larger there, unless it
                // already has.
                Some(content) => {
                    let real = content.real();
                    let mut reach = (width, height);
                    for (at, (target, current, page, edge)) in
                        [(width, now_width, real.0, left), (height, now_height, real.1, top)]
                            .into_iter()
                            .enumerate()
                    {
                        let waits = target > page + 0.5 && page <= current + 0.5;
                        content.waiting[at] = waits.then(|| {
                            let mut ahead = Spring::at_rest(current);
                            ahead.aim(t, target, travel);
                            Waiting { edge, extent: target, feel: travel, ahead }
                        });
                        if waits {
                            if at == 0 {
                                reach.0 = current;
                            } else {
                                reach.1 = current;
                            }
                        }
                    }
                    aim_picture(
                        picture,
                        t,
                        (left + reach.0 / 2.0, top + reach.1 / 2.0),
                        reach,
                        travel,
                        travel,
                    );
                }
                // An arriving window goes to its new seat at once, hidden, at the size it arrives at.
                None => {
                    let (.., arriving_width, arriving_height) = picture.aimed_at();
                    let resized =
                        (arriving_width - width).abs() > 0.5 || (arriving_height - height).abs() > 0.5;
                    picture.then_size = resized.then_some((seat, travel));
                    let (width, height) =
                        if resized { (arriving_width, arriving_height) } else { (width, height) };
                    aim_picture(
                        picture,
                        t,
                        (left + width / 2.0, top + height / 2.0),
                        (width, height),
                        travel,
                        travel,
                    );
                    let size = Size { width: round(self.w.target()), height: round(self.h.target()) };
                    self.place_at(if resized { Rect { origin: seat.origin, size } } else { seat });
                }
            }
            return;
        }
        self.x.aim(t, f64::from(to.origin.x), travel);
        self.y.aim(t, f64::from(to.origin.y), travel);
        if size_now {
            self.w.place(f64::from(to.size.width));
            self.h.place(f64::from(to.size.height));
        } else {
            self.w.aim(t, f64::from(to.size.width), travel);
            self.h.aim(t, f64::from(to.size.height), travel);
        }
    }

    fn place_at(&mut self, to: Rect) {
        self.x.place(f64::from(to.origin.x));
        self.y.place(f64::from(to.origin.y));
        self.w.place(f64::from(to.size.width));
        self.h.place(f64::from(to.size.height));
    }

    #[allow(clippy::too_many_arguments)]
    fn arrive(
        &mut self,
        t: f64,
        to: Rect,
        travel: Feel,
        size_now: bool,
        arrival: Arrival,
        make_picture: &mut PictureMaker,
        out: &mut Output,
    ) {
        // Already arriving by picture: this is only a new seat.
        if matches!(self.picture, Some(Picture { role: Role::StandIn { .. }, .. })) {
            return self.travel_to(t, to, travel, size_now);
        }
        // Leaving by picture: the picture turns round and comes back to stand in again.
        if let Some(picture) = self.picture.as_mut().filter(|picture| picture.role == Role::Leaving) {
            picture.role = Role::StandIn { revealing: false, reveal_to: 1.0 };
            picture.opacity.aim(t, 1.0, seconds(fade_of(arrival)));
            return self.travel_to(t, to, travel, size_now);
        }
        // Leaving in place, or already showing: come back up where it is.
        if self.alpha_now(t) > 0.0 {
            self.travel_to(t, to, travel, size_now);
            return self.set_alpha(t, 1.0, seconds(fade_of(arrival)));
        }
        let lift = FALLBACK_LIFT * self.scale;
        match arrival {
            Arrival::Glide { from, fade_ms } => {
                self.place_at(from);
                self.travel_to(t, to, travel, size_now);
                self.alpha = Some(Ramp::at(if fade_ms == 0 { 1.0 } else { 0.0 }));
                self.set_alpha(t, 1.0, seconds(fade_ms));
            }
            Arrival::Lift { by, fade_ms } => self.lift_in(t, to, travel, (0.0, f64::from(by)), fade_ms),
            Arrival::Pop { scale_percent, fade_ms, bounce_percent } => {
                let grow = Feel { bounce: f64::from(bounce_percent) / 100.0, ..travel };
                let (cx, cy, cw, ch) =
                    client_rect_of(self.offset, self.size_offset, self.inset, self.inset_size, to);
                let centre = (cx + cw / 2.0, cy + ch / 2.0);
                let start = f64::from(scale_percent) / 100.0;
                match make_picture(self.window) {
                    Ok(()) => self.stand_in(t, to, centre, start, travel, grow, fade_ms),
                    Err(reason) => {
                        out.fallbacks.push((self.window, reason));
                        self.lift_in(t, to, travel, (0.0, lift), fade_ms);
                    }
                }
            }
            Arrival::Unfold { from, fade_ms, bounce_percent } => {
                let grow = Feel { bounce: f64::from(bounce_percent) / 100.0, ..travel };
                let (cx, cy, cw, ch) =
                    client_rect_of(self.offset, self.size_offset, self.inset, self.inset_size, to);
                let origin = centre_of(from);
                let fit = (f64::from(from.size.width) / cw).min(f64::from(from.size.height) / ch);
                match make_picture(self.window) {
                    Ok(()) => self.stand_in(t, to, origin, fit, travel, grow, fade_ms),
                    Err(reason) => {
                        out.fallbacks.push((self.window, reason));
                        let way = unit(origin.0 - (cx + cw / 2.0), origin.1 - (cy + ch / 2.0))
                            .unwrap_or((0.0, 1.0));
                        self.lift_in(t, to, travel, (way.0 * lift, way.1 * lift), fade_ms);
                    }
                }
            }
        }
    }

    fn lift_in(&mut self, t: f64, to: Rect, travel: Feel, from_offset: (f64, f64), fade_ms: u32) {
        self.place_at(to);
        self.x.place(f64::from(to.origin.x) + from_offset.0);
        self.y.place(f64::from(to.origin.y) + from_offset.1);
        self.x.aim(t, f64::from(to.origin.x), travel);
        self.y.aim(t, f64::from(to.origin.y), travel);
        self.alpha = Some(Ramp::at(0.0));
        self.set_alpha(t, 1.0, seconds(fade_ms));
    }

    #[allow(clippy::too_many_arguments)]
    fn stand_in(
        &mut self,
        t: f64,
        to: Rect,
        from_centre: (f64, f64),
        from_scale: f64,
        travel: Feel,
        grow: Feel,
        fade_ms: u32,
    ) {
        self.place_at(to);
        self.alpha = Some(Ramp::at(0.0));
        let (cx, cy, cw, ch) = client_rect_of(self.offset, self.size_offset, self.inset, self.inset_size, to);
        let scale = from_scale.clamp(SMALLEST_PICTURE, 1.0);
        let mut picture = Picture {
            cx: Spring::at_rest(from_centre.0),
            cy: Spring::at_rest(from_centre.1),
            w: Spring::at_rest(cw * scale),
            h: Spring::at_rest(ch * scale),
            opacity: Ramp::at(0.0),
            role: Role::StandIn { revealing: false, reveal_to: 1.0 },
            then_size: None,
            content: None,
            issued: None,
        };
        picture.cx.aim(t, cx + cw / 2.0, travel);
        picture.cy.aim(t, cy + ch / 2.0, travel);
        picture.w.aim(t, cw, grow);
        picture.h.aim(t, ch, grow);
        picture.opacity.aim(t, 1.0, seconds(fade_ms));
        self.picture = Some(picture);
    }

    #[allow(clippy::too_many_arguments)]
    fn leave(
        &mut self,
        t: f64,
        to: Rect,
        travel: Feel,
        size_now: bool,
        leaving: Leaving,
        make_picture: &mut PictureMaker,
        out: &mut Output,
    ) {
        let fade_ms = match leaving {
            Leaving::Glide { fade_ms } | Leaving::Sink { fade_ms } | Leaving::Fold { fade_ms } => fade_ms,
        };
        let fold = matches!(leaving, Leaving::Fold { .. });
        let fade_from = if fold { t + FOLD_FADE_AT * travel.duration_s } else { t };
        // Arriving by picture: the picture turns round and leaves; the real window stays hidden.
        if let Some(picture) =
            self.picture.as_mut().filter(|picture| matches!(picture.role, Role::StandIn { .. }))
        {
            picture.role = Role::Leaving;
            // One travelling as itself leaves as the page its picture shows now, scaled from here on.
            let (.., width, height) = picture.now(t);
            if let Some(content) = &mut picture.content {
                let real = content.real();
                content.kept = Some((width.min(real.0), height.min(real.1)));
            }
            let (fx, fy, fw, fh) = if fold {
                let (cw, ch) = (picture.w.target(), picture.h.target());
                let fit = (f64::from(to.size.width) / cw)
                    .min(f64::from(to.size.height) / ch)
                    .clamp(SMALLEST_PICTURE, 1.0);
                let (x, y) = centre_of(to);
                (x - cw * fit / 2.0, y - ch * fit / 2.0, cw * fit, ch * fit)
            } else {
                client_rect_of(self.offset, self.size_offset, self.inset, self.inset_size, to)
            };
            aim_picture(picture, t, (fx + fw / 2.0, fy + fh / 2.0), (fw, fh), travel, travel);
            picture.opacity.aim_later(t, fade_from, 0.0, seconds(fade_ms));
            self.alpha = Some(Ramp::at(0.0));
            return;
        }
        if fold {
            let (bx, by, bw, bh) = self.belief(t);
            let (cx, cy, cw, ch) = self.client_of(bx, by, bw, bh);
            match make_picture(self.window) {
                Ok(()) => {
                    let fit = (f64::from(to.size.width) / cw)
                        .min(f64::from(to.size.height) / ch)
                        .clamp(SMALLEST_PICTURE, 1.0);
                    let mut picture = Picture {
                        cx: Spring::at_rest(cx + cw / 2.0),
                        cy: Spring::at_rest(cy + ch / 2.0),
                        w: Spring::at_rest(cw),
                        h: Spring::at_rest(ch),
                        opacity: Ramp::at(1.0),
                        role: Role::Leaving,
                        then_size: None,
                        content: None,
                        issued: None,
                    };
                    aim_picture(&mut picture, t, centre_of(to), (cw * fit, ch * fit), travel, travel);
                    picture.opacity.aim_later(t, fade_from, 0.0, seconds(fade_ms));
                    self.picture = Some(picture);
                    self.x.place(bx);
                    self.y.place(by);
                    self.alpha = Some(Ramp::at(0.0));
                }
                Err(reason) => {
                    out.fallbacks.push((self.window, reason));
                    let (tx, ty) = centre_of(to);
                    let way = unit(tx - (cx + cw / 2.0), ty - (cy + ch / 2.0)).unwrap_or((0.0, 1.0));
                    let sink = FALLBACK_LIFT * self.scale;
                    self.x.aim(t, bx + way.0 * sink, travel);
                    self.y.aim(t, by + way.1 * sink, travel);
                    self.set_alpha(t, 0.0, seconds(fade_ms));
                }
            }
            return;
        }
        self.travel_to(t, to, travel, size_now);
        self.set_alpha(t, 0.0, seconds(fade_ms));
    }

    fn begin_small(
        &mut self,
        queued: QueuedSmall,
        now: f64,
        make_picture: &mut PictureMaker,
        out: &mut Output,
    ) {
        let QueuedSmall { start, small, .. } = queued;
        if let Some(old) = self.small.take() {
            let shift = self.shift_of(&old, now);
            self.residue = Some(Residue { shift: shift.plus(self.residue_at(now)), since: now });
        }
        let (bx, by, bw, bh) = self.belief(now);
        let (cx, cy, cw, ch) = self.client_of(bx, by, bw, bh);
        let way = small.toward.and_then(|point| {
            unit(f64::from(point.x) - (cx + cw / 2.0), f64::from(point.y) - (cy + ch / 2.0))
        });
        let size = self.scale * f64::from(small.strength_percent) / 100.0;
        if small.name.swells() {
            match &mut self.picture {
                Some(Picture { role: Role::Overlay { ending }, opacity, .. }) => {
                    *ending = false;
                    opacity.aim(now, 1.0, OVERLAY_IN_S);
                }
                Some(_) => {}
                None => match make_picture(self.window) {
                    Ok(()) => {
                        let mut opacity = Ramp::at(0.0);
                        opacity.aim(start, 1.0, OVERLAY_IN_S);
                        self.picture = Some(Picture {
                            cx: Spring::at_rest(cx + cw / 2.0),
                            cy: Spring::at_rest(cy + ch / 2.0),
                            w: Spring::at_rest(cw),
                            h: Spring::at_rest(ch),
                            opacity,
                            role: Role::Overlay { ending: false },
                            then_size: None,
                            content: None,
                            issued: None,
                        });
                    }
                    Err(reason) => out.fallbacks.push((self.window, reason)),
                },
            }
        }
        self.small = Some(Small { name: small.name, start, way, size });
    }

    fn shift_of(&self, small: &Small, now: f64) -> Shift {
        let progress = (now - small.start) / small.name.duration_s();
        small.name.at(progress, small.way, small.size)
    }

    fn residue_at(&self, now: f64) -> Shift {
        let Some(residue) = &self.residue else { return Shift::default() };
        let omega = std::f64::consts::TAU / RESIDUE_S;
        let t = (now - residue.since).max(0.0);
        residue.shift.times((1.0 + omega * t) * (-omega * t).exp())
    }

    fn shift_now(&self, now: f64) -> Shift {
        let small = self.small.as_ref().map_or(Shift::default(), |small| self.shift_of(small, now));
        small.plus(self.residue_at(now))
    }

    fn tend_small(&mut self, now: f64) {
        if self.small.as_ref().is_some_and(|small| now >= small.start + small.name.duration_s()) {
            self.small = None;
            if let Some(Picture { role: Role::Overlay { ending }, opacity, .. }) = &mut self.picture
                && !*ending
            {
                *ending = true;
                opacity.aim(now, 0.0, PICTURE_FADE_S);
            }
        }
        let residue = self.residue_at(now);
        if self.residue.is_some()
            && residue.dx.abs() < 0.25
            && residue.dy.abs() < 0.25
            && residue.swell.abs() < 0.0002
        {
            self.residue = None;
        }
    }

    fn tend_picture(&mut self, now: f64, out: &mut Output) {
        // A window travelling as itself is sized along with its frame (unless its part is yet to
        // set off: it may be waiting for its page); a page that never says it has drawn itself
        // larger is taken to have, in time.
        let holding = self.pending.is_some();
        if let Some(picture @ Picture { role: Role::StandIn { revealing: false, .. }, .. }) =
            &mut self.picture
            && picture.content.is_some_and(|content| content.kept.is_none())
        {
            let frame = [picture.w, picture.h];
            if let Some(content) = &mut picture.content {
                if !holding {
                    content.follow(now, frame);
                }
                if content.behind() && now >= content.grew_at + PAINT_PATIENCE_S {
                    content.drawn = content.size;
                }
            }
            picture.grow_where_drawn(now);
        }
        let seat = self.seat;
        let Some(picture) = self.picture.as_mut() else { return };
        match picture.role {
            Role::StandIn { revealing: false, .. } if holding => {}
            Role::StandIn { revealing: false, reveal_to } => {
                // A small move laid over the picture ends before the window comes back under it.
                let there = [picture.cx, picture.cy, picture.w, picture.h]
                    .iter()
                    .all(|spring| spring.is_at_rest(now))
                    && picture.opacity.is_done(now)
                    && self.small.is_none()
                    && self.residue.is_none();
                if !there {
                    return;
                }
                // An arrival sent on to a seat of another size has arrived: it goes on there as a
                // picture of itself, at its own size.
                if let Some((seat, feel)) = picture.then_size.take() {
                    let (.., width, height) = picture.now(now);
                    picture.content = Some(Content::new((width.round(), height.round()), now));
                    self.travel_to(now, seat, feel, false);
                    return;
                }
                // A window travelling as itself has been sized along the way; it comes back under
                // its picture once it stands at its final size and its page has drawn itself
                // there, so nothing lays itself out again once it is real.
                let (.., width, height) = picture.aimed_at();
                if let Some(content) = &mut picture.content {
                    if content.waiting.iter().any(Option::is_some) {
                        return;
                    }
                    if content.size != (width, height) {
                        content.size = (width, height);
                        content.sized_at = now;
                        return;
                    }
                    if now < content.sized_at + SIZED_S || !content.caught_up(now) {
                        return;
                    }
                }
                if picture.content.is_some()
                    && let Some(seat) = seat
                {
                    self.x.place(f64::from(seat.origin.x));
                    self.y.place(f64::from(seat.origin.y));
                    self.w.place(f64::from(seat.size.width));
                    self.h.place(f64::from(seat.size.height));
                }
                let Some(picture) = self.picture.as_mut() else { return };
                picture.role = Role::StandIn { revealing: true, reveal_to };
                picture.opacity.aim_later(now, now + REVEAL_S, 0.0, PICTURE_FADE_S);
                let mut ramp = Ramp::at(0.0);
                ramp.aim(now, reveal_to, REVEAL_S);
                self.alpha = Some(ramp);
            }
            Role::StandIn { revealing: true, .. } | Role::Leaving | Role::Overlay { ending: true } => {
                if picture.opacity.target() == 0.0 && picture.opacity.is_done(now) {
                    self.picture = None;
                    out.dropped.push(self.window);
                }
            }
            Role::Overlay { ending: false } => {}
        }
    }

    fn issue(&mut self, now: f64, out: &mut Output) {
        let shift = self.shift_now(now);
        let (bx, by, bw, bh) = self.belief(now);
        if let Some(ramp) = self.alpha {
            let alpha = byte(ramp.value(now));
            if self.issued_alpha != Some(alpha) {
                let falls = self.issued_alpha.is_some_and(|issued| alpha < issued);
                if falls {
                    out.dimmed.push((self.window, alpha))
                } else {
                    out.alphas.push((self.window, alpha))
                }
                self.issued_alpha = Some(alpha);
                self.known_alpha = alpha;
            }
        }
        // A small move is laid over the picture of a window that stands in for it, never over the
        // hidden window, which waits in its seat (arriving) or rides under its picture at the size
        // it has been given (travelling as itself), so the pointer lands on the page it sees.
        let (at, size) = match &self.picture {
            Some(picture @ Picture { role: Role::StandIn { .. }, content: Some(content), .. }) => {
                let (left, top, ..) = picture.now(now);
                (
                    Point { x: round(left + shift.dx), y: round(top + shift.dy) } - self.inset,
                    Size { width: round(content.size.0), height: round(content.size.1) } - self.inset_size,
                )
            }
            picture => {
                let standing_in = matches!(picture, Some(Picture { role: Role::StandIn { .. }, .. }));
                let carried = if standing_in { Shift::default() } else { shift };
                (
                    Point { x: round(bx + carried.dx), y: round(by + carried.dy) } + self.offset,
                    Size { width: round(bw), height: round(bh) } + self.size_offset,
                )
            }
        };
        if self.issued_at != Some(at) || self.issued_size != Some(size) {
            let resized = (self.issued_size != Some(size)).then_some(size);
            let unseen = self.issued_alpha == Some(0);
            out.placed.push(Placed { window: self.window, to: at, size: resized, unseen });
            self.issued_at = Some(at);
            self.issued_size = Some(size);
        }
        let client = self.client_of(bx + shift.dx, by + shift.dy, bw, bh);
        if let Some(picture) = self.picture.as_mut() {
            let swell = 1.0 + shift.swell;
            let (cx, cy, w, h) = match picture.role {
                Role::Overlay { .. } => {
                    (client.0 + client.2 / 2.0, client.1 + client.3 / 2.0, client.2 * swell, client.3 * swell)
                }
                Role::StandIn { .. } => (
                    picture.cx.value(now) + shift.dx,
                    picture.cy.value(now) + shift.dy,
                    picture.w.value(now) * swell,
                    picture.h.value(now) * swell,
                ),
                Role::Leaving => {
                    (picture.cx.value(now), picture.cy.value(now), picture.w.value(now), picture.h.value(now))
                }
            };
            let left = round(cx - w / 2.0);
            let top = round(cy - h / 2.0);
            let rect = Rect {
                origin: Point { x: left, y: top },
                size: Size {
                    width: (round(cx + w / 2.0) - left).max(1),
                    height: (round(cy + h / 2.0) - top).max(1),
                },
            };
            // A page is shown at its own size, as far as it is drawn; leaving, the part of it last
            // shown is scaled to wherever it goes.
            let shown = match picture.content {
                None => Shown::Whole,
                Some(Content { kept: Some((width, height)), .. }) => {
                    Shown::Part(Size { width: round(width).max(1), height: round(height).max(1) })
                }
                Some(content) => {
                    let (width, height) = content.real();
                    Shown::Own {
                        page: Size { width: round(width).max(1), height: round(height).max(1) },
                        inset: self.inset,
                    }
                }
            };
            let opacity = byte(picture.opacity.value(now));
            if picture.issued != Some((rect, shown, opacity)) {
                out.pictured.push(Pictured { window: self.window, rect, shown, opacity });
                picture.issued = Some((rect, shown, opacity));
            }
        }
    }

    // Ends whatever is under way at once, as `release` promises.
    fn finish(&mut self, now: f64, out: &mut Output) {
        // A window travelling as itself stays where its picture is, at the size it was given.
        let (bx, by, bw, bh) = match &self.picture {
            Some(picture @ Picture { content: Some(content), .. }) => {
                let (left, top, ..) = picture.now(now);
                let (x, y, width, height) = (left, top, content.size.0, content.size.1);
                (
                    x - f64::from(self.offset.x + self.inset.x),
                    y - f64::from(self.offset.y + self.inset.y),
                    width - f64::from(self.size_offset.width + self.inset_size.width),
                    height - f64::from(self.size_offset.height + self.inset_size.height),
                )
            }
            _ => self.belief(now),
        };
        self.pending = None;
        self.then = None;
        self.queued_small = None;
        self.small = None;
        self.residue = None;
        self.x.place(bx);
        self.y.place(by);
        self.w.place(bw);
        self.h.place(bh);
        let alpha_target = match self.picture.as_ref().map(|picture| picture.role) {
            Some(Role::StandIn { reveal_to, .. }) => Some(reveal_to),
            Some(Role::Leaving) => Some(0.0),
            _ => self.alpha.map(|ramp| ramp.target()),
        };
        if let Some(target) = alpha_target {
            self.alpha = Some(Ramp::at(target));
        }
        if self.picture.take().is_some() {
            out.dropped.push(self.window);
        }
        self.issue(now, out);
        if self.motion_run.take().is_some() {
            out.landed.push(self.window);
        }
        self.small_run = None;
    }
}

fn aim_picture(
    picture: &mut Picture,
    t: f64,
    centre: (f64, f64),
    size: (f64, f64),
    travel: Feel,
    grow: Feel,
) {
    picture.cx.aim(t, centre.0, travel);
    picture.cy.aim(t, centre.1, travel);
    picture.w.aim(t, size.0, grow);
    picture.h.aim(t, size.1, grow);
}

fn client_rect_of(
    offset: Point,
    size_offset: Size,
    inset: Point,
    inset_size: Size,
    belief: Rect,
) -> (f64, f64, f64, f64) {
    (
        f64::from(belief.origin.x + offset.x + inset.x),
        f64::from(belief.origin.y + offset.y + inset.y),
        f64::from(belief.size.width + size_offset.width + inset_size.width),
        f64::from(belief.size.height + size_offset.height + inset_size.height),
    )
}

// A part for a window already out that the app means to change in size on its way.
fn changes_size(part: &PlanPart) -> bool {
    matches!(part.showing, Showing::Kept | Showing::Fade { .. })
        && !part.size_now
        && part.at.size != part.to.size
}

// A part that shows a window for the first time.
fn arrives(part: &PlanPart) -> bool {
    matches!(part.showing, Showing::Arrive(_))
}

// A part for a window already out that the app makes larger, and smaller in no direction.
fn only_grows(part: &PlanPart) -> bool {
    let (from, to) = (part.at.size, part.to.size);
    changes_size(part) && to.width >= from.width && to.height >= from.height
}

fn centre_of(rect: Rect) -> (f64, f64) {
    (
        f64::from(rect.origin.x) + f64::from(rect.size.width) / 2.0,
        f64::from(rect.origin.y) + f64::from(rect.size.height) / 2.0,
    )
}

fn unit(dx: f64, dy: f64) -> Option<(f64, f64)> {
    let length = dx.hypot(dy);
    (length > 0.5).then(|| (dx / length, dy / length))
}

fn fade_of(arrival: Arrival) -> u32 {
    match arrival {
        Arrival::Glide { fade_ms, .. }
        | Arrival::Lift { fade_ms, .. }
        | Arrival::Pop { fade_ms, .. }
        | Arrival::Unfold { fade_ms, .. } => fade_ms,
    }
}

fn seconds(ms: u32) -> f64 {
    f64::from(ms) / 1000.0
}

fn byte(opacity: f64) -> u8 {
    (opacity.clamp(0.0, 1.0) * 255.0).round() as u8
}

// `Math.round`, as the app rounds: a half goes up.
fn round(value: f64) -> i32 {
    (value + 0.5).floor() as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Travel;

    const A: Window = Window(0xa);

    fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
        Rect { origin: Point { x, y }, size: Size { width, height } }
    }

    // A window at 200%, whose frame is its belief moved by a border the app leaves out.
    fn measured() -> Measured {
        Measured { frame: rect(-13, 0, 426, 313), client: rect(0, 0, 400, 300), scale: 2.0, alpha: 255 }
    }

    fn glide_across() -> PlanPart {
        PlanPart {
            window: A,
            at: rect(0, 0, 400, 300),
            to: rect(1200, 0, 400, 300),
            after_ms: 0,
            travel: Travel { duration_ms: 300, bounce_percent: 0 },
            size_now: false,
            showing: Showing::Kept,
            via: None,
        }
    }

    fn no_pictures(_: Window) -> Result<(), Fallback> {
        Err(Fallback::NoHost)
    }

    // Where the window's frame was put on each frame, read every 60th of a second.
    fn path(bodies: &mut Bodies, from_s: f64, frames: usize) -> Vec<(f64, Point)> {
        let mut at = Point { x: -13, y: 0 };
        let mut out = Vec::new();
        for frame in 0..frames {
            let now = from_s + frame as f64 / 60.0;
            let step = bodies.frame(now, &mut no_pictures);
            if let Some(placed) = step.placed.iter().find(|placed| placed.window == A) {
                at = placed.to;
            }
            out.push((now, at));
        }
        out
    }

    #[test]
    fn a_small_move_rides_on_a_moving_window_and_leaves_it_on_its_path() {
        let mut moving = Bodies::default();
        let mut nodding = Bodies::default();
        for bodies in [&mut moving, &mut nodding] {
            assert!(
                bodies
                    .plan(1, 0.0, &[glide_across()], &mut |_| Some(measured()), &mut |_| None, &mut |_| true)
                    .is_empty()
            );
        }
        let nod = Move { window: A, name: Name::Nod, toward: None, strength_percent: 100, after_ms: 0 };
        let plain = path(&mut moving, 0.0, 4);
        let laid = path(&mut nodding, 0.0, 4);
        assert_eq!(plain, laid);
        assert!(nodding.gesture(2, 0.05, &[nod], &mut |_| Some(measured())).is_empty());

        let plain = path(&mut moving, 4.0 / 60.0, 60);
        let laid = path(&mut nodding, 4.0 / 60.0, 60);
        let mut dipped = 0;
        for ((now, along), (_, over)) in plain.iter().zip(&laid) {
            // Sideways the nod changes nothing: the window keeps its spring's path.
            assert_eq!(over.x, along.x, "at {now:.3}s");
            let progress = (now - 0.05) / Name::Nod.duration_s();
            let dip = if (0.0..=1.0).contains(&progress) {
                9.0 * 2.0 * (std::f64::consts::PI * progress).sin()
            } else {
                0.0
            };
            assert!(
                (f64::from(over.y - along.y) - dip).abs() <= 1.0,
                "at {now:.3}s: {} under {}",
                over.y,
                along.y
            );
            dipped = dipped.max(over.y - along.y);
        }
        assert!(dipped >= 17, "the nod dipped only {dipped} pixels");
        // Both end where the spring puts the window, in its real frame.
        assert_eq!(laid.last().unwrap().1, Point { x: 1187, y: 0 });
        assert_eq!(plain.last().unwrap().1, Point { x: 1187, y: 0 });
        let mut settled = moving.frame(2.0, &mut no_pictures).settled;
        settled.extend(nodding.frame(2.0, &mut no_pictures).settled);
        assert!(settled.is_empty(), "already settled on the way: {settled:?}");
        assert!(moving.is_idle() && nodding.is_idle());
    }

    fn pictures(_: Window) -> Result<(), Fallback> {
        Ok(())
    }

    fn reseat_to(to: Rect) -> PlanPart {
        PlanPart { to, ..glide_across() }
    }

    // Every frame of a plan for window A, a 60th of a second apart, until nothing is left to do.
    fn frames(bodies: &mut Bodies, from_s: f64, until_s: f64) -> Vec<(f64, Output)> {
        let mut out = Vec::new();
        let mut now = from_s;
        while now < until_s {
            out.push((now, bodies.frame(now, &mut pictures)));
            now += 1.0 / 60.0;
        }
        out
    }

    fn reseated(to: Rect) -> Bodies {
        let mut bodies = Bodies::default();
        let measure = &mut |_| Some(measured());
        assert!(bodies.plan(1, 0.0, &[reseat_to(to)], measure, &mut |_| None, &mut |_| true).is_empty());
        bodies
    }

    // The client size the window was given in a placement (its frame is 26 by 13 larger).
    fn client_of_placed(placed: &Placed) -> Option<(i32, i32)> {
        placed.size.map(|size| (size.width - 26, size.height - 13))
    }

    #[test]
    fn a_window_that_shrinks_is_sized_along_with_its_frame_and_comes_back_once_its_page_has_drawn() {
        let mut bodies = reseated(rect(600, 0, 200, 150));
        let mut seen = frames(&mut bodies, 0.0, 0.05);
        // Its first frame puts the picture exactly over the window, all of its page at its own
        // size, and only then hides the window, which is not moved or sized yet.
        let (_, first) = &seen[0];
        let page = |width, height| Shown::Own { page: Size { width, height }, inset: Point { x: 13, y: 0 } };
        assert_eq!(
            first.pictured,
            vec![Pictured { window: A, rect: rect(0, 0, 400, 300), shown: page(400, 300), opacity: 255 }]
        );
        assert_eq!(first.dimmed, vec![(A, 0)]);
        assert!(first.placed.is_empty(), "{:?}", first.placed);
        // Run until it is given its final size, then say its page has drawn itself there.
        let mut now = 0.05;
        while !seen
            .iter()
            .any(|(_, out)| out.placed.iter().any(|placed| client_of_placed(placed) == Some((200, 150))))
        {
            assert!(now < 1.0, "never given its final size");
            seen.push((now, bodies.frame(now, &mut pictures)));
            now += 1.0 / 60.0;
        }
        bodies.painted(A, Size { width: 200, height: 150 }, now);
        seen.extend(frames(&mut bodies, now, 2.0));
        // It is sized along the way, unseen, never smaller than the frame it is shown in (but for
        // the last few pixels, where it takes its final size early), and the page is shown at its
        // own size, never beyond what the window was given.
        let mut given = (400, 300);
        let mut sizings = 0;
        let mut drawn_last = None;
        for (now, out) in &seen {
            for placed in &out.placed {
                if let Some(client) = client_of_placed(placed) {
                    assert!(placed.unseen, "at {now:.3}s: sized where it could be seen");
                    given = client;
                    sizings += 1;
                }
            }
            for drawn in &out.pictured {
                if drawn.opacity < 255 {
                    continue;
                }
                assert!(
                    f64::from(given.0) + FINAL_PX >= f64::from(drawn.rect.size.width)
                        && f64::from(given.1) + FINAL_PX >= f64::from(drawn.rect.size.height),
                    "at {now:.3}s: given {given:?} under {drawn:?}"
                );
                let Shown::Own { page, .. } = drawn.shown else { panic!("at {now:.3}s: {drawn:?}") };
                assert!(page.width <= given.0 && page.height <= given.1, "at {now:.3}s: {drawn:?}");
                drawn_last = Some((*now, drawn.rect));
            }
        }
        assert!(sizings >= 4, "sized only {sizings} times on its way");
        // It takes its final size before its picture has come to rest, and comes back under it
        // only once its page has drawn itself there.
        let (final_at, _) = seen
            .iter()
            .find(|(_, out)| out.placed.iter().any(|placed| client_of_placed(placed) == Some((200, 150))))
            .unwrap();
        let rest_at = seen
            .iter()
            .filter(|(_, out)| out.pictured.iter().any(|drawn| drawn.opacity == 255))
            .map(|(now, _)| *now)
            .fold(0.0, f64::max);
        assert!(*final_at < rest_at, "sized at {final_at:.3}s, at rest at {rest_at:.3}s");
        assert_eq!(drawn_last.map(|(_, rect)| rect), Some(rect(600, 0, 200, 150)));
        let shown =
            seen.iter().find(|(_, out)| out.alphas.iter().any(|(_, alpha)| *alpha > 0)).expect("shown");
        assert!(shown.0 >= now, "shown at {:.3}s before its page drew itself at {now:.3}s", shown.0);
        assert!(shown.0 < now + PAINT_PATIENCE_S, "shown at {:.3}s: it waited for nothing", shown.0);
        assert!(bodies.is_idle());
    }

    // A plan that sends A to a larger seat to its left and B, already out, to a new place.
    fn growing_with(to: Rect) -> Bodies {
        let mut bodies = Bodies::default();
        let rider = PlanPart {
            window: B,
            at: rect(1000, 400, 400, 300),
            to: rect(1000, 0, 400, 300),
            ..glide_across()
        };
        let measure = &mut |window| {
            Some(if window == B {
                Measured { frame: rect(987, 400, 426, 313), client: rect(1000, 400, 400, 300), ..measured() }
            } else {
                measured()
            })
        };
        let parts = [reseat_to(to), rider];
        assert!(bodies.plan(1, 0.0, &parts, measure, &mut |_| None, &mut |_| true).is_empty());
        bodies
    }

    const B: Window = Window(0xb);

    fn picture_of(out: &Output, window: Window) -> Option<Rect> {
        out.pictured.iter().find(|drawn| drawn.window == window).map(|drawn| drawn.rect)
    }

    #[test]
    fn a_plan_that_makes_a_window_larger_waits_for_its_page_then_it_moves_and_grows_as_one() {
        let mut bodies = growing_with(rect(-200, 0, 600, 500));
        let waiting = frames(&mut bodies, 0.0, 0.05);
        // The window goes under its picture and is given a larger size at once, unseen; nothing
        // of the plan moves meanwhile.
        let given = waiting[0].1.placed.iter().find_map(client_of_placed).expect("sized at once");
        assert!(given.0 > 400 && given.0 <= 600 && given.1 > 300 && given.1 <= 500, "given {given:?}");
        for (now, out) in &waiting {
            assert!(
                picture_of(out, A).is_none_or(|rect| rect == rect_at(0, 0, 400, 300)),
                "at {now:.3}s: {out:?}"
            );
            assert!(picture_of(out, B).is_none(), "at {now:.3}s: B set off");
        }
        // Once its page has drawn itself there, the plan sets off: the window moves and grows on
        // the same frame, and the window riding with it sets off with it.
        bodies.painted(A, Size { width: given.0, height: given.1 }, 0.05);
        let moving = frames(&mut bodies, 0.05, 1.5);
        let first = moving
            .iter()
            .position(|(_, out)| picture_of(out, A).is_some_and(|rect| rect != rect_at(0, 0, 400, 300)))
            .unwrap();
        let rect = picture_of(&moving[first].1, A).unwrap();
        assert!(
            rect.origin.x < 0 && rect.size.width > 400 && rect.origin.x + rect.size.width == 400,
            "{rect:?}"
        );
        let rider = moving
            .iter()
            .position(|(_, out)| picture_of(out, B).is_some_and(|rect| rect.origin.y < 400))
            .unwrap();
        assert_eq!(rider, first);
        // And it ends there, shown.
        let last = moving.iter().rev().find_map(|(_, out)| picture_of(out, A)).unwrap();
        assert_eq!(last.size, Size { width: 600, height: 500 });
        assert!(moving.iter().any(|(_, out)| out.alphas.contains(&(A, 255))));
        assert!(bodies.is_idle());
    }

    fn rect_at(x: i32, y: i32, width: i32, height: i32) -> Rect {
        rect(x, y, width, height)
    }

    #[test]
    fn a_plan_waiting_for_a_page_that_never_answers_goes_on_in_time() {
        let mut bodies = growing_with(rect(-200, 0, 600, 500));
        let seen = frames(&mut bodies, 0.0, 1.5);
        let moved = seen
            .iter()
            .find(|(_, out)| picture_of(out, A).is_some_and(|rect| rect != rect_at(0, 0, 400, 300)))
            .expect("moved in the end");
        assert!(moved.0 >= HOLD_PATIENCE_S, "moved at {:.3}s", moved.0);
        assert!(moved.0 < HOLD_PATIENCE_S + 0.05, "moved only at {:.3}s", moved.0);
        assert!(bodies.is_idle());
    }

    #[test]
    fn a_side_that_grows_while_another_shrinks_waits_for_its_page_and_the_plan_does_not() {
        // Narrower and taller, as the console stepping aside.
        let mut bodies = reseated(rect(0, 0, 200, 500));
        let seen = frames(&mut bodies, 0.0, 0.1);
        let given = seen
            .iter()
            .rev()
            .flat_map(|(_, out)| out.placed.iter().rev())
            .find_map(client_of_placed)
            .expect("sized");
        assert!(given.1 > 300, "its height was not given ahead: {given:?}");
        let narrower =
            seen.iter().filter_map(|(_, out)| picture_of(out, A)).any(|rect| rect.size.width < 400);
        assert!(narrower, "it did not set off at once");
        for (now, out) in &seen {
            if let Some(rect) = picture_of(out, A) {
                assert_eq!(rect.size.height, 300, "at {now:.3}s it grew before its page");
            }
        }
        bodies.painted(A, Size { width: given.0, height: given.1 }, 0.1);
        let rest = frames(&mut bodies, 0.1, 2.0);
        assert!(rest.iter().filter_map(|(_, out)| picture_of(out, A)).any(|rect| rect.size.height > 300));
        let last = rest.iter().rev().find_map(|(_, out)| picture_of(out, A)).unwrap();
        assert_eq!(last.size, Size { width: 200, height: 500 });
        assert!(bodies.is_idle());
    }

    #[test]
    fn an_arrival_waits_for_its_page_to_draw_itself_and_goes_on_in_time_without_word() {
        use crate::protocol::Arrival;
        let hidden = Measured { alpha: 0, ..measured() };
        let pop = Showing::Arrive(Arrival::Pop { scale_percent: 86, fade_ms: 80, bounce_percent: 0 });
        let arriving = PlanPart { to: rect(0, 0, 400, 300), showing: pop, ..glide_across() };
        let first_shown = |painted_at: Option<f64>| {
            let mut bodies = Bodies::default();
            assert!(
                bodies
                    .plan(1, 0.0, &[arriving], &mut |_| Some(hidden), &mut |_| None, &mut |_| true)
                    .is_empty()
            );
            let mut now = 0.0;
            loop {
                if painted_at.is_some_and(|at| now >= at) {
                    bodies.painted(A, Size { width: 400, height: 300 }, now);
                }
                let out = bodies.frame(now, &mut pictures);
                if out.pictured.iter().any(|drawn| drawn.opacity > 0) {
                    return now;
                }
                assert!(now < 1.0, "never shown");
                now += 1.0 / 60.0;
            }
        };
        // Nothing of it is shown until its page has said it drew itself, then it arrives at once.
        let shown = first_shown(Some(0.05));
        assert!((0.05..0.05 + 2.0 / 60.0).contains(&shown), "shown at {shown:.3}s");
        // A page that never says so is taken to have drawn itself in time.
        let shown = first_shown(None);
        assert!((HOLD_PATIENCE_S..HOLD_PATIENCE_S + 2.0 / 60.0).contains(&shown), "shown at {shown:.3}s");
    }

    #[test]
    fn an_arrival_sent_to_a_seat_of_another_size_keeps_its_size_until_it_has_arrived() {
        use crate::protocol::Arrival;
        let mut bodies = Bodies::default();
        let hidden = Measured { alpha: 0, ..measured() };
        let pop = Showing::Arrive(Arrival::Pop { scale_percent: 86, fade_ms: 80, bounce_percent: 0 });
        let arriving = PlanPart { to: rect(0, 0, 400, 300), showing: pop, ..glide_across() };
        assert!(
            bodies.plan(1, 0.0, &[arriving], &mut |_| Some(hidden), &mut |_| None, &mut |_| true).is_empty()
        );
        // Its page has drawn itself, so the arrival sets off at once.
        bodies.painted(A, Size { width: 400, height: 300 }, 0.0);
        let mut seen = frames(&mut bodies, 0.0, 0.09);
        let elsewhere = PlanPart {
            at: rect(0, 0, 400, 300),
            to: rect(600, 0, 200, 600),
            showing: Showing::Fade { opacity_percent: 100, duration_ms: 80 },
            ..glide_across()
        };
        assert!(bodies.plan(2, 0.09, &[elsewhere], &mut |_| None, &mut |_| None, &mut |_| true).is_empty());
        seen.extend(frames(&mut bodies, 0.09, 2.0));
        // The window keeps its size while its scaled picture travels, so its page is never
        // resized under it; the picture keeps the shape it arrives at until it has arrived.
        let sized = seen
            .iter()
            .position(|(_, out)| out.placed.iter().any(|placed| placed.size.is_some()))
            .expect("sized in the end");
        for (now, out) in &seen[..sized] {
            for drawn in &out.pictured {
                let shape = f64::from(drawn.rect.size.width) / f64::from(drawn.rect.size.height);
                assert!((shape - 4.0 / 3.0).abs() < 0.02, "at {now:.3}s: {drawn:?}");
            }
        }
        // Then it goes on as itself and ends in its new seat, shown.
        let last = seen.iter().rev().find_map(|(_, out)| out.pictured.first()).unwrap();
        assert_eq!(last.rect.size, Size { width: 200, height: 600 });
        assert!(seen.iter().any(|(_, out)| out.alphas.iter().any(|(_, alpha)| *alpha == 255)));
        assert!(bodies.is_idle());
    }
}
