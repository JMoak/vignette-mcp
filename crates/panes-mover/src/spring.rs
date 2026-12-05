//! One value moving on a damped spring, in closed form.
//!
//! A spring is described as Apple describes it: how long the move feels (`duration`) and how much
//! it bounces (`bounce`, 0 for none). With a mass of one, stiffness is `(2π / duration)²` and the
//! damping ratio is `1 − bounce`. The value at any time is worked out from the moment the spring
//! was last given a target, its value and its velocity then, so it does not depend on how often it
//! is asked: two clocks that read the same time read the same value.

use std::f64::consts::TAU;

/// Within this of its target and slower than `REST_SPEED`, a value is at rest and stays there.
pub const REST_DISTANCE: f64 = 0.25;
pub const REST_SPEED: f64 = 4.0;

/// How long a move feels and how much it bounces (0 to 0.9).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Feel {
    pub duration_s: f64,
    pub bounce: f64,
}

impl Feel {
    pub const JUMP: Feel = Feel { duration_s: 0.0, bounce: 0.0 };

    pub fn new(duration_ms: u32, bounce_percent: u32) -> Feel {
        Feel {
            duration_s: f64::from(duration_ms) / 1000.0,
            bounce: f64::from(bounce_percent.min(90)) / 100.0,
        }
    }
}

/// A value, where it is going, and how: everything needed to say where it is at any later time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spring {
    target: f64,
    // Where it was relative to the target, and how fast it was going, when it last set off.
    offset: f64,
    velocity: f64,
    since_s: f64,
    feel: Feel,
}

impl Spring {
    pub fn at_rest(value: f64) -> Spring {
        Spring { target: value, offset: 0.0, velocity: 0.0, since_s: 0.0, feel: Feel::JUMP }
    }

    /// Sends the value to a new target from where it is and as fast as it is going at `now_s`.
    pub fn aim(&mut self, now_s: f64, target: f64, feel: Feel) {
        let (value, velocity) = self.state(now_s);
        *self = Spring { target, offset: value - target, velocity, since_s: now_s, feel };
    }

    /// Puts the value somewhere at once, still.
    pub fn place(&mut self, value: f64) {
        *self = Spring::at_rest(value);
    }

    /// A value that is here and going this fast at `now_s`, to be given a target next: how a
    /// picture taking over from a moving window carries its speed on.
    pub fn moving(now_s: f64, value: f64, velocity: f64) -> Spring {
        let feel = Feel { duration_s: 1.0, bounce: 0.0 };
        Spring { target: value, offset: 0.0, velocity, since_s: now_s, feel }
    }

    pub fn target(&self) -> f64 {
        self.target
    }

    /// The same motion described from an origin moved by `delta`: every value moves by `delta`.
    pub fn shifted(self, delta: f64) -> Spring {
        Spring { target: self.target + delta, ..self }
    }

    pub fn value(&self, now_s: f64) -> f64 {
        self.state(now_s).0
    }

    pub fn is_at_rest(&self, now_s: f64) -> bool {
        let (value, velocity) = self.state(now_s);
        (value - self.target).abs() <= REST_DISTANCE && velocity.abs() <= REST_SPEED
    }

    /// The value and its velocity (units a second) at `now_s`.
    pub fn state(&self, now_s: f64) -> (f64, f64) {
        let t = (now_s - self.since_s).max(0.0);
        if self.feel.duration_s <= 0.0 || (self.offset == 0.0 && self.velocity == 0.0) {
            return (self.target, 0.0);
        }
        let omega = TAU / self.feel.duration_s;
        let zeta = 1.0 - self.feel.bounce;
        let (x0, v0) = (self.offset, self.velocity);
        let (x, v) = if zeta >= 1.0 {
            let b = v0 + omega * x0;
            let decay = (-omega * t).exp();
            ((x0 + b * t) * decay, (v0 - omega * b * t) * decay)
        } else {
            let alpha = omega * (1.0 - zeta * zeta).sqrt();
            let c = x0;
            let d = (v0 + zeta * omega * x0) / alpha;
            let decay = (-zeta * omega * t).exp();
            let (sin, cos) = (alpha * t).sin_cos();
            let x = decay * (c * cos + d * sin);
            let v = -zeta * omega * x + decay * (-c * alpha * sin + d * alpha * cos);
            (x, v)
        };
        if x.abs() <= REST_DISTANCE && v.abs() <= REST_SPEED && t > 0.0 {
            return (self.target, 0.0);
        }
        (self.target + x, v)
    }
}

/// A straight-line change over a time, used for opacity: it starts from where the value is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ramp {
    from: f64,
    to: f64,
    since_s: f64,
    duration_s: f64,
}

impl Ramp {
    pub fn at(value: f64) -> Ramp {
        Ramp { from: value, to: value, since_s: 0.0, duration_s: 0.0 }
    }

    pub fn aim(&mut self, now_s: f64, to: f64, duration_s: f64) {
        self.aim_later(now_s, now_s, to, duration_s);
    }

    /// Holds where it is until `start_s`, then goes to `to` over the time.
    pub fn aim_later(&mut self, now_s: f64, start_s: f64, to: f64, duration_s: f64) {
        let from = self.value(now_s);
        *self = Ramp { from, to, since_s: start_s, duration_s: duration_s.max(0.0) };
    }

    pub fn target(&self) -> f64 {
        self.to
    }

    pub fn value(&self, now_s: f64) -> f64 {
        if now_s <= self.since_s {
            return self.from;
        }
        if self.duration_s <= 0.0 || now_s >= self.since_s + self.duration_s {
            return self.to;
        }
        self.from + (self.to - self.from) * (now_s - self.since_s) / self.duration_s
    }

    pub fn is_done(&self, now_s: f64) -> bool {
        self.value(now_s) == self.to
    }

    /// How long it still has to go, from `now_s`.
    pub fn left_s(&self, now_s: f64) -> f64 {
        (self.since_s + self.duration_s - now_s).max(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A reference worked step by step with tiny steps, as the motion study's drawing does.
    fn stepped(from: f64, to: f64, velocity: f64, feel: Feel, until_s: f64) -> Vec<(f64, f64)> {
        let stiffness = (TAU / feel.duration_s).powi(2);
        let damping = 2.0 * TAU * (1.0 - feel.bounce) / feel.duration_s;
        let (mut x, mut v, mut t) = (from, velocity, 0.0);
        let h = 1e-6;
        let mut out = Vec::new();
        let mut next_mark = 0.0;
        while t <= until_s {
            if t >= next_mark {
                out.push((t, x));
                next_mark += 0.01;
            }
            v += (-stiffness * (x - to) - damping * v) * h;
            x += v * h;
            t += h;
        }
        out
    }

    #[test]
    fn follows_the_stepped_reference_for_every_bounce() {
        for bounce in [0.0, 0.15, 0.3, 0.4] {
            let feel = Feel { duration_s: 0.3, bounce };
            let mut spring = Spring::at_rest(0.0);
            spring.aim(0.0, 1000.0, feel);
            for (t, expected) in stepped(0.0, 1000.0, 0.0, feel, 0.6) {
                let value = spring.value(t);
                // Once at rest it holds its target exactly, which the reference only approaches.
                let allowed = if value == 1000.0 { REST_DISTANCE } else { 0.05 };
                assert!(
                    (value - expected).abs() < allowed,
                    "bounce {bounce} at {t:.2}s: {value} is not {expected}"
                );
            }
        }
    }

    #[test]
    fn settles_exactly_on_its_target() {
        for bounce in [0.0, 0.2, 0.4] {
            let mut spring = Spring::at_rest(-40.0);
            spring.aim(1.0, 1200.0, Feel { duration_s: 0.25, bounce });
            assert_eq!(spring.value(3.0), 1200.0);
            assert_eq!(spring.state(3.0).1, 0.0);
            assert!(spring.is_at_rest(3.0));
            assert!(!spring.is_at_rest(1.05));
        }
    }

    #[test]
    fn overshoots_no_further_than_its_bounce_allows() {
        for bounce in [0.0, 0.1, 0.15, 0.26, 0.3, 0.4] {
            let mut spring = Spring::at_rest(0.0);
            spring.aim(0.0, 1000.0, Feel { duration_s: 0.3, bounce });
            let zeta: f64 = 1.0 - bounce;
            let bound = if bounce == 0.0 {
                0.0
            } else {
                (-std::f64::consts::PI * zeta / (1.0 - zeta * zeta).sqrt()).exp()
            };
            let peak = (0..=2000).map(|ms| spring.value(f64::from(ms) / 1000.0)).fold(f64::MIN, f64::max);
            let overshoot = (peak - 1000.0) / 1000.0;
            assert!(overshoot <= bound + 1e-9, "bounce {bounce}: overshoot {overshoot} over {bound}");
            if bounce >= 0.15 {
                assert!(
                    overshoot >= bound * 0.9,
                    "bounce {bounce}: overshoot {overshoot} well under {bound}"
                );
            }
        }
    }

    #[test]
    fn keeps_its_value_and_velocity_when_given_a_new_target() {
        let mut spring = Spring::at_rest(0.0);
        let feel = Feel { duration_s: 0.22, bounce: 0.0 };
        spring.aim(0.300, 800.0, feel);
        let before = spring.state(0.370);
        spring.aim(0.370, -300.0, Feel { duration_s: 0.22, bounce: 0.2 });
        let after = spring.state(0.370);
        assert!((before.0 - after.0).abs() < 1e-9, "value jumped from {} to {}", before.0, after.0);
        assert!((before.1 - after.1).abs() < 1e-9, "velocity broke from {} to {}", before.1, after.1);
        // And the path stays smooth just after: no restart from standstill.
        let soon = spring.state(0.371);
        assert!((soon.1 - before.1).abs() < before.1.abs() * 0.5, "velocity {} then {}", before.1, soon.1);
    }
}
