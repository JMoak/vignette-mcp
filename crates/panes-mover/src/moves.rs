//! The small moves a window makes where it stands, as drawn in the motion study (2026-12-04).
//!
//! Each is a curve over its own time that starts and ends at nothing, so it can be laid over
//! wherever the window is, still or moving. Sizes are in the app's units and are scaled by the
//! window's display scale and the strength asked for.

use std::f64::consts::{PI, TAU};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Name {
    Nudge,
    Nod,
    Shake,
    Hop,
    Lean,
    Settle,
    Breathe,
    Recoil,
}

/// What a move adds at one moment: a shift, and a swell of the window's picture (0 for none).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Shift {
    pub dx: f64,
    pub dy: f64,
    pub swell: f64,
}

impl Name {
    pub fn named(word: &str) -> Option<Name> {
        Some(match word {
            "nudge" => Name::Nudge,
            "nod" => Name::Nod,
            "shake" => Name::Shake,
            "hop" => Name::Hop,
            "lean" => Name::Lean,
            "settle" => Name::Settle,
            "breathe" => Name::Breathe,
            "recoil" => Name::Recoil,
            _ => return None,
        })
    }

    pub fn duration_s(self) -> f64 {
        match self {
            Name::Nudge | Name::Hop => 0.38,
            Name::Nod => 0.24,
            Name::Shake => 0.34,
            Name::Lean => 0.32,
            Name::Settle => 0.30,
            Name::Breathe => 3.6,
            Name::Recoil => 0.22,
        }
    }

    /// Whether the move swells the window, which only a picture can show.
    pub fn swells(self) -> bool {
        matches!(self, Name::Settle | Name::Breathe)
    }

    /// The move at `progress` (0 to 1), given the way it points (a unit vector, or none) and the
    /// scale its sizes are multiplied by.
    pub fn at(self, progress: f64, way: Option<(f64, f64)>, scale: f64) -> Shift {
        let p = progress.clamp(0.0, 1.0);
        let along = |size: f64| match way {
            Some((ux, uy)) => Shift { dx: ux * size * scale, dy: uy * size * scale, swell: 0.0 },
            None => Shift::default(),
        };
        match self {
            // Two short pushes of 10, dying away; toward the point if there is one, else sideways.
            Name::Nudge => {
                let size = 10.0 * (TAU * 2.0 * p).sin() * (1.0 - p);
                if way.is_some() { along(size) } else { Shift { dx: -size * scale, ..Shift::default() } }
            }
            Name::Nod => Shift { dy: 9.0 * (PI * p).sin() * scale, ..Shift::default() },
            Name::Shake => Shift { dx: 8.0 * (TAU * 3.0 * p).sin() * (1.0 - p) * scale, ..Shift::default() },
            Name::Hop => {
                let up = if p < 0.66 {
                    -16.0 * (PI * p / 0.66).sin()
                } else {
                    -5.0 * (PI * (p - 0.66) / 0.34).sin()
                };
                Shift { dy: up * scale, ..Shift::default() }
            }
            Name::Lean => along(12.0 * (PI * p).sin()),
            Name::Recoil => along(-6.0 * (PI * p).sin() * (1.0 - p)),
            // A 2% swell easing out. The study's curve dips just under full size at the end; a
            // picture smaller than its window would let the window's edge show, so it stops at full.
            Name::Settle => {
                Shift { swell: (0.02 * (p * PI * 1.5).cos() * (1.0 - p)).max(0.0), ..Shift::default() }
            }
            Name::Breathe => Shift { swell: 0.012 * (0.5 - 0.5 * (TAU * 3.0 * p).cos()), ..Shift::default() },
        }
    }
}

impl Shift {
    pub fn plus(self, other: Shift) -> Shift {
        Shift { dx: self.dx + other.dx, dy: self.dy + other.dy, swell: self.swell + other.swell }
    }

    pub fn times(self, factor: f64) -> Shift {
        Shift { dx: self.dx * factor, dy: self.dy * factor, swell: self.swell * factor }
    }
}
