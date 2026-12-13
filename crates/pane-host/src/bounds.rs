#[cfg(test)]
use crate::scene::{H, W};

const LIMIT: i32 = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    left: i32,
    top: i32,
    units: i32,
}

impl Bounds {
    pub const DEFAULT: Self = Self { left: 96, top: 48, units: 80 };

    pub fn parse(text: &str) -> Option<Self> {
        let mut numbers = text.split(',');
        let mut number = || numbers.next()?.parse::<i32>().ok();
        let (left, top, width, height) = (number()?, number()?, number()?, number()?);
        if numbers.next().is_some() || !(-LIMIT..=LIMIT).contains(&left) || !(-LIMIT..=LIMIT).contains(&top) {
            return None;
        }
        let mut size = Self::from_size(width, height)?;
        size.left = left;
        size.top = top;
        Some(size)
    }

    pub fn from_size(width: i32, height: i32) -> Option<Self> {
        let units = width / 14;
        ((40..=80).contains(&units) && width == 14 * units && height == 9 * units)
            .then_some(Self { units, ..Self::DEFAULT })
    }

    pub fn size(self) -> [i32; 2] {
        [self.units * 14, self.units * 9]
    }

    pub fn origin(self, reduced: bool) -> [i32; 2] {
        if reduced { self.seat() } else { [(self.left - 64).max(-LIMIT), (self.top + 24).min(LIMIT)] }
    }

    pub fn seat(self) -> [i32; 2] {
        [self.left, self.top]
    }

    pub fn rect(self) -> [i32; 4] {
        let [w, h] = self.size();
        [self.left, self.top, self.left + w, self.top + h]
    }

    // The first physical pixel belonging to a logical cell is its ceiling.
    // Hit testing takes the inverse floor, including for negative coordinates.
    pub fn edge(self, logical: i32) -> i32 {
        (logical * self.units + 39) / 40
    }
    pub fn logical(self, pixel: i32) -> i32 {
        (pixel * 40).div_euclid(self.units)
    }
    pub fn font(self, logical: i32) -> i32 {
        (logical * self.units + 20) / 40
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_placement_before_opening_a_window() {
        assert_eq!(Bounds::parse("96,48,1120,720"), Some(Bounds::DEFAULT));
        let bounds = Bounds::parse("-1000000,1000000,560,360").unwrap();
        assert_eq!(bounds.origin(false), [-LIMIT, LIMIT]);
        assert_eq!(bounds.origin(true), bounds.seat());
        for bad in [
            "10,20,560",
            "10,20,560,360,0",
            "1000001,20,560,360",
            "0,-1000001,560,360",
            "1,2,0,0",
            "0,0,546,351",
            "0,0,1134,729",
            "0,0,700,451",
            "0,0,561,360",
            "0,0,640,414",
            "1,2,3.5,360",
            "0,0,-2147483648,0",
            "2147483648,0,560,360",
        ] {
            assert_eq!(Bounds::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn every_pixel_picks_the_same_cell_the_host_drew_at_every_scale() {
        for units in 40..=80 {
            let bounds = Bounds::from_size(14 * units, 9 * units).unwrap();
            assert_eq!(bounds.size(), [bounds.edge(W), bounds.edge(H)]);
            assert_eq!(bounds.logical(-1), -1);
            for cell in 0..W {
                assert_eq!(bounds.logical(bounds.edge(cell)), cell);
                assert_eq!(bounds.logical(bounds.edge(cell + 1) - 1), cell);
            }
        }
    }
}
