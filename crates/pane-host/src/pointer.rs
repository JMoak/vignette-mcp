use crate::scene::Regions;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Feedback {
    pub rect: [i32; 4],
    pub pressed: bool,
}

#[derive(Default)]
pub(crate) struct Pointer {
    generation: u64,
    visible_since: u64,
    hits: Regions,
    armed: Option<u8>,
    hot: Option<u8>,
    remainder: i32,
}

impl Pointer {
    pub fn presented(&mut self, generation: u64, hits: Regions, now: u64) {
        *self = Self { generation, visible_since: now, hits, ..Self::default() };
    }

    pub fn over(&self, x: i32, y: i32) -> bool {
        self.hits.at(x, y).is_some()
    }

    pub fn moved(&mut self, x: i32, y: i32, time: u32, now: u64) {
        self.hot = self.target(x, y, time, now);
        if self.armed != self.hot {
            self.armed = None;
        }
    }

    pub fn feedback(&self) -> Option<Feedback> {
        let rect = self.hits.rect(self.armed.or(self.hot)?)?;
        Some(Feedback { rect, pressed: self.armed.is_some() })
    }

    pub fn down(&mut self, x: i32, y: i32, time: u32, now: u64) -> bool {
        self.armed = self.target(x, y, time, now);
        self.hot = self.hot.filter(|token| self.armed == Some(*token));
        self.armed.is_some()
    }

    pub fn up(&mut self, x: i32, y: i32, time: u32, now: u64) -> Option<(u64, u8)> {
        let target = self.target(x, y, time, now);
        if self.hot != target {
            self.hot = None;
        }
        let token = self.armed.take()?;
        (target == Some(token)).then_some((self.generation, token))
    }

    pub fn wheel(&mut self, delta: i16, time: u32, now: u64) -> Option<(u64, u8)> {
        let [up, down] = self.hits.wheel?;
        if !self.fresh(time, now) || self.armed.is_some() {
            return None;
        }
        let target = if delta > 0 { up } else { down };
        if target == 0 {
            self.remainder = 0;
            return None;
        }
        self.remainder += i32::from(delta);
        if self.remainder.abs() < 120 {
            return None;
        }
        self.remainder %= 120;
        Some((self.generation, target))
    }

    pub fn cancel(&mut self) {
        self.remainder = 0;
        self.hot = None;
        self.armed = None;
    }

    fn target(&self, x: i32, y: i32, time: u32, now: u64) -> Option<u8> {
        self.fresh(time, now).then(|| self.hits.at(x, y)).flatten()
    }

    fn fresh(&self, time: u32, now: u64) -> bool {
        // A queued mouse message has only the low 32 bits of system uptime. An
        // event in the same tick as a repaint could belong to the previous frame.
        let age = (now as u32).wrapping_sub(time) as u64;
        age < now.saturating_sub(self.visible_since)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Protocol, picture};

    fn targets() -> Regions {
        let input = "scene-v1 560 360\nfill 0 0 560 360 #000000\nhit 10 40 240 64 1\nhit 10 104 240 64 2";
        picture(input, Protocol::Interactive).unwrap().hits
    }

    #[test]
    fn a_press_requires_one_matching_down_and_up_inside_the_target() {
        let mut p = Pointer::default();
        assert!(!p.down(10, 40, 10, 11));
        p.presented(9, targets(), 20);
        assert!(p.over(10, 40));
        assert!(!p.over(250, 40));
        assert_eq!(p.up(10, 40, 25, 26), None);
        assert!(!p.down(9, 40, 26, 26));
        assert_eq!(p.up(10, 40, 27, 27), None);
        assert!(p.down(10, 40, 30, 30));
        assert_eq!(p.up(10, 104, 31, 32), None);
        assert!(p.down(10, 40, 40, 40));
        p.cancel();
        assert_eq!(p.up(10, 40, 41, 41), None);
        assert!(p.down(10, 104, 50, 50));
        assert_eq!(p.up(249, 167, 52, 52), Some((9, 2)));
        assert_eq!(p.up(249, 167, 53, 54), None);
    }

    #[test]
    fn crossing_a_boundary_never_rearms_a_drag_and_chrome_belongs_to_one_picture() {
        let mut p = Pointer::default();
        let a = Feedback { rect: [10, 40, 250, 104], pressed: false };
        let b = Feedback { rect: [10, 104, 250, 168], pressed: false };
        p.presented(1, targets(), 20);
        p.moved(12, 40, 20, 22);
        assert_eq!(p.feedback(), None);
        p.moved(12, 40, 23, 24);
        assert_eq!(p.feedback(), Some(a));
        assert!(p.down(12, 40, 25, 26));
        p.moved(36, 45, 27, 28);
        assert_eq!(p.feedback(), Some(Feedback { pressed: true, ..a }));
        p.moved(36, 104, 29, 30);
        assert_eq!(p.feedback(), Some(b));
        p.moved(36, 103, 31, 32);
        assert_eq!(p.up(36, 103, 33, 34), None);
        assert_eq!(p.feedback(), Some(a));
        assert!(p.down(36, 103, 35, 36));
        assert_eq!(p.up(36, 103, 37, 38), Some((1, 1)));
        assert_eq!(p.feedback(), Some(a));
        p.cancel();
        assert_eq!(p.feedback(), None);
        p.moved(12, 40, 39, 40);
        assert!(p.down(12, 40, 41, 42));
        p.presented(2, targets(), 43);
        assert_eq!(p.feedback(), None);
        assert_eq!(p.up(12, 40, 44, 45), None);
    }

    #[test]
    fn smooth_wheel_steps_cannot_cross_a_repaint_or_a_held_press() {
        let mut p = Pointer::default();
        let hits = || {
            picture(
                "scene-v1 560 360\nfill 0 0 560 360 #111111\nhit 1 1 2 2 3\nhit 3 1 2 2 4\nwheel 3 4",
                Protocol::Animated,
            )
            .unwrap()
            .hits
        };
        p.presented(1, hits(), 100);
        assert_eq!(p.wheel(120, 99, 101), None);
        assert_eq!(p.wheel(60, 100, 101), None);
        assert_eq!(p.wheel(60, 101, 101), None);
        p.presented(2, hits(), 102);
        assert_eq!(p.wheel(60, 103, 104), None);
        assert_eq!(p.wheel(60, 104, 105), Some((2, 3)));
        assert_eq!(p.wheel(-80, 105, 106), None);
        assert_eq!(p.wheel(-40, 106, 107), Some((2, 4)));
        assert!(p.down(1, 1, 107, 108));
        assert_eq!(p.wheel(120, 108, 109), None);
        assert_eq!(p.up(1, 1, 109, 110), Some((2, 3)));
        p.presented(3, targets(), 115);
        assert_eq!(p.wheel(120, 116, 116), None);
    }

    #[test]
    fn paint_discards_both_held_and_queued_presses_even_at_tick_wrap() {
        let mut p = Pointer::default();
        p.presented(1, targets(), 10);
        assert!(p.down(10, 40, 11, 12));
        p.presented(2, targets(), 20);
        assert_eq!(p.up(10, 40, 21, 22), None);
        assert!(!p.down(10, 40, 19, 23));
        assert!(!p.down(10, 40, 20, 23));
        assert_eq!(p.up(10, 40, 24, 24), None);
        let rollover = 1_u64 << 32;
        p.presented(3, targets(), rollover - 2);
        assert!(!p.down(10, 40, u32::MAX - 2, rollover + 1));
        assert!(p.down(10, 40, u32::MAX, rollover + 2));
        assert_eq!(p.up(10, 40, 3, rollover + 3), Some((3, 1)));
    }
}
