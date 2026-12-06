//! Plans marked `above` (`plan <id> above ...`, since 0.5.1). For the length of such an act its
//! windows stand at the top of the windows kept always on top, so neither what they come out of
//! (the app's small panel, kept on top itself) nor another app's window, the one in front included,
//! hides them or the pictures that stand in for them. As each window lands it goes back to the top
//! of the ordinary windows, under the panel, keeping the act's own order whatever order its windows
//! land in. Nothing here calls the system: the desk hands in the window system as `Bands`, and the
//! tests hand in a fake of it.

use crate::screen::Window;

/// What an act marked above asks of the order windows stand in. No call activates a window,
/// changes the focus, moves or sizes a window, or moves an owner.
pub trait Bands {
    /// Whether the window already stands among the windows kept on top: it is, or a window that
    /// owns it is.
    fn on_top(&self, window: Window) -> bool;
    /// Puts the window at the top of the windows kept on top.
    fn raise(&mut self, window: Window);
    /// Puts the window at the top of the ordinary windows, then directly under `under` if given.
    fn lower(&mut self, window: Window, under: Option<Window>);
    /// The mover's hosts go back directly above the windows they picture, in those windows' band.
    /// With `lifting` false no window is raised any longer, and a hidden host leaves the top band.
    fn hosts(&mut self, lifting: bool);
}

/// The windows marked plans have raised and not yet put back, and those already put back while
/// others of theirs travel, each with its rank: raised later is higher.
#[derive(Default)]
pub struct Lifted {
    raised: Vec<Raised>,
    landed: Vec<Raised>,
    ranks: u64,
}

#[derive(Debug, Clone, Copy)]
struct Raised {
    window: Window,
    rank: u64,
    // It stood among the windows kept on top before the act, and stays there.
    kept: bool,
}

impl Lifted {
    pub fn holds(&self, window: Window) -> bool {
        self.raised.iter().any(|raised| raised.window == window)
    }

    /// A marked line's windows, the lowest first: each goes to the top of the top band in turn, so
    /// they keep the order they stand in (the lead, which the app stacks on top, stays on top). A
    /// window raised already is raised again in the new line's order.
    pub fn raise(&mut self, lowest_first: &[Window], bands: &mut dyn Bands) {
        if lowest_first.is_empty() {
            return;
        }
        for window in lowest_first {
            let kept = match self.raised.iter().position(|raised| raised.window == *window) {
                Some(at) => self.raised.remove(at).kept,
                None => bands.on_top(*window),
            };
            self.landed.retain(|landed| landed.window != *window);
            self.ranks += 1;
            bands.raise(*window);
            self.raised.push(Raised { window: *window, rank: self.ranks, kept });
        }
        bands.hosts(true);
    }

    /// Windows whose part has ended (or was ended: released, taken by a glide or play, the mover
    /// stopping). Each one raised goes back to the top of the ordinary windows, under any window
    /// of its act already back there that stood above it; one kept on top before stays on top.
    /// Windows never raised are passed over without a call.
    pub fn land(&mut self, windows: &[Window], bands: &mut dyn Bands) {
        let mut any = false;
        for window in windows {
            let Some(at) = self.raised.iter().position(|raised| raised.window == *window) else { continue };
            let raised = self.raised.remove(at);
            any = true;
            if raised.kept {
                continue;
            }
            let above = self.landed.iter().filter(|landed| landed.rank > raised.rank);
            let under = above.min_by_key(|landed| landed.rank).map(|landed| landed.window);
            bands.lower(raised.window, under);
            self.landed.push(raised);
        }
        if any {
            self.after_landing(bands);
        }
    }

    /// A window that is no longer the app's is let go without a call.
    pub fn forget(&mut self, window: Window, bands: &mut dyn Bands) {
        let held = self.holds(window);
        self.raised.retain(|raised| raised.window != window);
        self.landed.retain(|landed| landed.window != window);
        if held {
            self.after_landing(bands);
        }
    }

    fn after_landing(&mut self, bands: &mut dyn Bands) {
        let lifting = !self.raised.is_empty();
        if !lifting {
            self.landed.clear();
        }
        bands.hosts(lifting);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bodies::{Bodies, Measured, Output};
    use crate::protocol::{Arrival, Fallback, PlanPart, Showing, Travel};
    use crate::screen::{Point, Rect, Size};

    const A: Window = Window(0xa);
    const B: Window = Window(0xb);
    const C: Window = Window(0xc);
    const PANEL: Window = Window(0x9a);
    const OTHER_APP: Window = Window(0x0e);

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Call {
        Raise(Window),
        Lower(Window, Option<Window>),
        Hosts(bool),
    }

    /// The order windows stand in, as Windows keeps it: from the top down, the windows kept on
    /// top first. It records every call made of it.
    struct Desktop {
        order: Vec<Window>,
        on_top: Vec<Window>,
        calls: Vec<Call>,
    }

    impl Desktop {
        // The app's small panel kept on top, another app's window in front of everything else,
        // and the act's windows under it.
        fn behind_other_work(act_top_down: &[Window]) -> Desktop {
            let mut order = vec![PANEL, OTHER_APP];
            order.extend_from_slice(act_top_down);
            Desktop { order, on_top: vec![PANEL], calls: Vec::new() }
        }

        fn ordinary_top(&self) -> usize {
            self.order.iter().position(|window| !self.on_top.contains(window)).unwrap_or(self.order.len())
        }

        fn lowered(&self) -> Vec<Window> {
            self.calls
                .iter()
                .filter_map(|call| if let Call::Lower(window, _) = call { Some(*window) } else { None })
                .collect()
        }
    }

    impl Bands for Desktop {
        fn on_top(&self, window: Window) -> bool {
            self.on_top.contains(&window)
        }

        fn raise(&mut self, window: Window) {
            self.calls.push(Call::Raise(window));
            self.order.retain(|standing| *standing != window);
            self.order.insert(0, window);
            if !self.on_top.contains(&window) {
                self.on_top.push(window);
            }
        }

        fn lower(&mut self, window: Window, under: Option<Window>) {
            self.calls.push(Call::Lower(window, under));
            self.on_top.retain(|standing| *standing != window);
            self.order.retain(|standing| *standing != window);
            let mut at = self.ordinary_top();
            if let Some(above) =
                under.and_then(|under| self.order.iter().position(|standing| *standing == under))
            {
                at = above + 1;
            }
            self.order.insert(at, window);
        }

        fn hosts(&mut self, lifting: bool) {
            self.calls.push(Call::Hosts(lifting));
        }
    }

    fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
        Rect { origin: Point { x, y }, size: Size { width, height } }
    }

    // A window at 200%, whose frame is its belief moved by a border the app leaves out; `alpha` 0
    // for one the app has shown at opacity 0 to arrive.
    fn measured(alpha: u8) -> Measured {
        Measured { frame: rect(-13, 0, 426, 313), client: rect(0, 0, 400, 300), scale: 2.0, alpha }
    }

    fn travel(window: Window, to: Rect, after_ms: u32) -> PlanPart {
        PlanPart {
            window,
            at: rect(0, 0, 400, 300),
            to,
            after_ms,
            travel: Travel { duration_ms: 300, bounce_percent: 0 },
            size_now: false,
            showing: Showing::Kept,
            via: None,
        }
    }

    // Out of the panel: a picture of it unfolds from the panel's building to its seat.
    fn unfolding(window: Window, to: Rect, after_ms: u32) -> PlanPart {
        let from = rect(1700, 900, 104, 88);
        let showing = Showing::Arrive(Arrival::Unfold { from, fade_ms: 90, bounce_percent: 10 });
        PlanPart { showing, ..travel(window, to, after_ms) }
    }

    fn pictures(_: Window) -> Result<(), Fallback> {
        Ok(())
    }

    // What the desk does with a plan: the bodies take it, and a marked one's windows are raised,
    // the lowest first. Windows that only travel go as themselves here, not as pictures.
    fn read(
        bodies: &mut Bodies,
        lifted: &mut Lifted,
        desk: &mut Desktop,
        now: f64,
        above: bool,
        parts: &[PlanPart],
        alpha: u8,
    ) {
        let missing =
            bodies.plan(1, now, parts, &mut |_| Some(measured(alpha)), &mut |_| None, &mut |_| false);
        assert!(missing.is_empty());
        if above {
            let windows: Vec<Window> = parts.iter().map(|part| part.window).collect();
            lifted.raise(&windows, desk);
        }
    }

    // What the desk does with a frame's output: windows that landed go back.
    fn put_back(lifted: &mut Lifted, desk: &mut Desktop, out: &Output) {
        lifted.land(&out.landed, desk);
    }

    // Every frame, a 60th of a second apart, from `from_s` until nothing moves; each frame's
    // output and the number of calls made by then.
    fn run(
        bodies: &mut Bodies,
        lifted: &mut Lifted,
        desk: &mut Desktop,
        from_s: f64,
        until_s: f64,
    ) -> Vec<(f64, Output, usize)> {
        let mut seen = Vec::new();
        let mut now = from_s;
        while now < until_s && !bodies.is_idle() {
            let out = bodies.frame(now, &mut pictures);
            put_back(lifted, desk, &out);
            seen.push((now, out, desk.calls.len()));
            now += 1.0 / 60.0;
        }
        seen
    }

    #[test]
    fn a_marked_act_raises_its_windows_in_their_order_and_puts_each_back_as_it_lands_with_the_lead_on_top() {
        // C is the lead, stacked on top by the app, and sets off first; A, the lowest, last.
        let mut desk = Desktop::behind_other_work(&[C, B, A]);
        let (mut bodies, mut lifted) = (Bodies::default(), Lifted::default());
        let parts = [
            unfolding(A, rect(100, 100, 400, 300), 80),
            unfolding(B, rect(150, 150, 400, 300), 40),
            unfolding(C, rect(200, 200, 400, 300), 0),
        ];
        read(&mut bodies, &mut lifted, &mut desk, 0.0, true, &parts, 0);
        // Raised as the line is read, the lowest first, then the hosts follow them up: the act
        // stands over the panel and the other app's window in its own order.
        assert_eq!(desk.calls, [Call::Raise(A), Call::Raise(B), Call::Raise(C), Call::Hosts(true)]);
        assert_eq!(desk.order, [C, B, A, PANEL, OTHER_APP]);
        for window in [A, B, C] {
            bodies.painted(window, Size { width: 400, height: 300 }, 0.0);
        }
        let seen = run(&mut bodies, &mut lifted, &mut desk, 0.0, 3.0);
        assert!(bodies.is_idle(), "still moving after 3 s");
        // Each goes back on the frame its picture hands over to it, not before; the lead first
        // (it set off first), each later one under those of the act already back above it.
        assert_eq!(
            desk.calls[4..],
            [
                Call::Lower(C, None),
                Call::Hosts(true),
                Call::Lower(B, Some(C)),
                Call::Hosts(true),
                Call::Lower(A, Some(B)),
                Call::Hosts(false),
            ]
        );
        for window in [A, B, C] {
            let handed_over =
                seen.iter().position(|(_, out, _)| out.dropped.contains(&window)).expect("handed over");
            let shown =
                seen.iter().position(|(_, out, _)| out.alphas.contains(&(window, 255))).expect("shown");
            let call = desk
                .calls
                .iter()
                .position(|call| matches!(call, Call::Lower(lowered, _) if *lowered == window));
            let lowered = call.and_then(|call| seen.iter().position(|(_, _, calls)| *calls > call));
            assert_eq!(lowered, Some(handed_over), "{window:?} put back on another frame than its handover");
            assert!(shown <= handed_over, "{window:?} put back before it was fully shown");
        }
        // Nothing is left on top but the panel; the act stands over the other app's window, the
        // lead on top, under the panel.
        assert_eq!(desk.on_top, [PANEL]);
        assert_eq!(desk.order, [PANEL, C, B, A, OTHER_APP]);
    }

    #[test]
    fn nothing_is_left_on_top_when_an_act_is_cut_short_retargeted_taken_or_stopped() {
        let seat = rect(1200, 0, 400, 300);
        let fresh = || (Desktop::behind_other_work(&[B, A]), Bodies::default(), Lifted::default());

        // Cut short: a released window goes back at once, where it stopped; the other when it lands.
        let (mut desk, mut bodies, mut lifted) = fresh();
        read(&mut bodies, &mut lifted, &mut desk, 0.0, true, &[travel(A, seat, 0), travel(B, seat, 0)], 255);
        run(&mut bodies, &mut lifted, &mut desk, 0.0, 0.1);
        let out = bodies.release(A, 0.1);
        put_back(&mut lifted, &mut desk, &out);
        assert_eq!(desk.lowered(), [A]);
        assert!(desk.on_top.contains(&B), "B was put back before it landed");
        run(&mut bodies, &mut lifted, &mut desk, 0.1, 3.0);
        assert_eq!(desk.lowered(), [A, B]);
        assert_eq!(desk.calls.last(), Some(&Call::Hosts(false)));
        assert_eq!(
            (desk.on_top.as_slice(), desk.order.as_slice()),
            (&[PANEL][..], &[PANEL, B, A, OTHER_APP][..])
        );

        // Retargeted by a line that is not marked: it keeps standing above until it lands there.
        let (mut desk, mut bodies, mut lifted) = fresh();
        read(&mut bodies, &mut lifted, &mut desk, 0.0, true, &[travel(A, seat, 0)], 255);
        run(&mut bodies, &mut lifted, &mut desk, 0.0, 0.1);
        let elsewhere = PlanPart { at: seat, ..travel(A, rect(600, 400, 400, 300), 0) };
        read(&mut bodies, &mut lifted, &mut desk, 0.1, false, &[elsewhere], 255);
        let seen = run(&mut bodies, &mut lifted, &mut desk, 0.1, 3.0);
        let arrived = seen
            .iter()
            .rposition(|(_, out, _)| out.placed.iter().any(|placed| placed.window == A))
            .expect("moved");
        assert_eq!(
            seen[arrived].1.placed.iter().find(|placed| placed.window == A).map(|placed| placed.to),
            Some(Point { x: 587, y: 400 })
        );
        let lowered = seen.iter().position(|(_, _, calls)| *calls > 2).expect("put back");
        assert!(lowered >= arrived, "put back on frame {lowered}, before it arrived on frame {arrived}");
        assert_eq!(desk.lowered(), [A]);
        assert_eq!(desk.on_top, [PANEL]);

        // Taken by a glide or a play: it goes back before the glide moves it.
        let (mut desk, mut bodies, mut lifted) = fresh();
        read(&mut bodies, &mut lifted, &mut desk, 0.0, true, &[travel(A, seat, 0)], 255);
        run(&mut bodies, &mut lifted, &mut desk, 0.0, 0.1);
        let (_, out) = bodies.take_out(A, 0.1).expect("held");
        put_back(&mut lifted, &mut desk, &out);
        assert_eq!(desk.lowered(), [A]);
        assert_eq!(desk.on_top, [PANEL]);

        // Stopped (the mover's input closes): every window goes back, the act's order kept.
        let (mut desk, mut bodies, mut lifted) = fresh();
        read(&mut bodies, &mut lifted, &mut desk, 0.0, true, &[travel(A, seat, 0), travel(B, seat, 0)], 255);
        run(&mut bodies, &mut lifted, &mut desk, 0.0, 0.1);
        let out = bodies.release_all(0.1);
        put_back(&mut lifted, &mut desk, &out);
        assert_eq!(desk.calls.last(), Some(&Call::Hosts(false)));
        assert_eq!(
            (desk.on_top.as_slice(), desk.order.as_slice()),
            (&[PANEL][..], &[PANEL, B, A, OTHER_APP][..])
        );

        // A window that stops being the app's is let go without a call.
        let (mut desk, mut bodies, mut lifted) = fresh();
        read(&mut bodies, &mut lifted, &mut desk, 0.0, true, &[travel(A, seat, 0)], 255);
        lifted.forget(A, &mut desk);
        assert!(desk.lowered().is_empty() && !lifted.holds(A));
        assert_eq!(desk.calls.last(), Some(&Call::Hosts(false)));
    }

    #[test]
    fn an_unmarked_act_changes_no_band() {
        let mut desk = Desktop::behind_other_work(&[C, B, A]);
        let (mut bodies, mut lifted) = (Bodies::default(), Lifted::default());
        let parts = [
            unfolding(A, rect(100, 100, 400, 300), 80),
            unfolding(B, rect(150, 150, 400, 300), 40),
            unfolding(C, rect(200, 200, 400, 300), 0),
        ];
        read(&mut bodies, &mut lifted, &mut desk, 0.0, false, &parts, 0);
        run(&mut bodies, &mut lifted, &mut desk, 0.0, 3.0);
        let out = bodies.release_all(3.0);
        put_back(&mut lifted, &mut desk, &out);
        assert!(bodies.is_idle());
        assert_eq!(desk.calls, []);
        assert_eq!(desk.order, [PANEL, OTHER_APP, C, B, A]);
    }

    #[test]
    fn a_window_kept_on_top_before_the_act_is_raised_with_it_and_stays_on_top() {
        let mut desk = Desktop::behind_other_work(&[B, A]);
        desk.on_top.push(A);
        let (mut bodies, mut lifted) = (Bodies::default(), Lifted::default());
        let seat = rect(1200, 0, 400, 300);
        read(&mut bodies, &mut lifted, &mut desk, 0.0, true, &[travel(A, seat, 0), travel(B, seat, 0)], 255);
        run(&mut bodies, &mut lifted, &mut desk, 0.0, 3.0);
        assert_eq!(desk.lowered(), [B]);
        assert!(desk.on_top.contains(&A) && !desk.on_top.contains(&B));
        assert_eq!(desk.calls.last(), Some(&Call::Hosts(false)));
    }
}
