pub const MAX_BYTES: usize = 262144;
pub const W: i32 = 560;
pub const H: i32 = 360;
pub const CLOSE: [i32; 4] = [W - 36, 0, W, 36];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Paint,
    Interactive,
    Animated,
}

pub struct Picture<'a> {
    pub draws: Vec<Draw<'a>>,
    pub hits: Regions,
    pub sprites: Vec<Sprite>,
}

#[derive(Default)]
pub struct Regions {
    regions: Vec<Region>,
    pub(crate) wheel: Option<[u8; 2]>,
}

struct Region {
    rect: [i32; 4],
    token: u8,
}

fn token(raw: &str) -> Result<u8, &'static str> {
    let token = raw.parse::<u8>().map_err(|_| "invalid hit token")?;
    if token > 64 || raw != token.to_string() {
        return Err("invalid hit token");
    }
    Ok(token)
}

pub(crate) fn intersects([x0, y0, x1, y1]: [i32; 4], [l, t, r, b]: [i32; 4]) -> bool {
    x0 < r && l < x1 && y0 < b && t < y1
}

impl Regions {
    fn add(&mut self, rect: [i32; 4], raw: &str) -> Result<(), &'static str> {
        let token = token(raw)?;
        if token == 0
            || intersects(rect, CLOSE)
            || self.regions.iter().any(|h| h.token == token || intersects(h.rect, rect))
        {
            return Err("ambiguous hit region");
        }
        self.regions.push(Region { rect, token });
        Ok(())
    }

    pub(crate) fn rect(&self, token: u8) -> Option<[i32; 4]> {
        self.regions.iter().find(|hit| hit.token == token).map(|hit| hit.rect)
    }

    pub fn at(&self, x: i32, y: i32) -> Option<u8> {
        self.regions.iter().find_map(|hit| {
            let [l, t, r, b] = hit.rect;
            ((l..r).contains(&x) && (t..b).contains(&y)).then_some(hit.token)
        })
    }
}

pub const MAX_SPRITES: usize = 3;

pub struct Sprite {
    pub(crate) rect: [i32; 4],
    pixels: Vec<u32>,
    ends: Vec<u64>,
    phase: u64,
}

fn color(raw: &str) -> Result<u32, &'static str> {
    let rgb = raw
        .strip_prefix('#')
        .filter(|s| s.len() == 6 && s.bytes().all(|c| c.is_ascii_hexdigit()))
        .ok_or("invalid color")?;
    u32::from_str_radix(rgb, 16).map_err(|_| "invalid color")
}

impl Sprite {
    fn parse(rect: [i32; 4], tail: &mut std::str::SplitN<'_, char>) -> Result<Self, &'static str> {
        let [l, t, r, b] = rect;
        if r - l > 84 || b - t > 80 || intersects(rect, CLOSE) {
            return Err("invalid sprite rect");
        }
        let number = |s: &str| {
            s.parse::<u16>()
                .ok()
                .filter(|_| s.bytes().all(|c| c.is_ascii_digit()))
                .ok_or("invalid sprite timing")
        };
        let phase = u64::from(number(tail.next().ok_or("missing phase")?)?);
        let mut end = 0;
        let mut ends = Vec::new();
        for ms in tail.next().ok_or("missing durations")?.split(',') {
            let ms = number(ms)?;
            if ends.len() >= 12 || !(60..=5000).contains(&ms) {
                return Err("invalid sprite cadence");
            }
            end += u64::from(ms);
            ends.push(end);
        }
        let mut palette = Vec::new();
        for ink in tail.next().ok_or("missing palette")?.split(',') {
            if palette.len() >= 64 {
                return Err("oversized palette");
            }
            palette.push(color(ink)?);
        }
        let data = tail.next().ok_or("missing pixels")?;
        let cells = ((r - l) * (b - t)) as usize;
        if data.len() != cells * ends.len() {
            return Err("invalid pixel count");
        }
        let mut pixels = Vec::with_capacity(data.len());
        for code in data.bytes() {
            let index = match code {
                b'A'..=b'Z' => code - b'A',
                b'a'..=b'z' => code - b'a' + 26,
                b'0'..=b'9' => code - b'0' + 52,
                b'-' => 62,
                b'_' => 63,
                _ => return Err("bad pixel"),
            };
            pixels.push(*palette.get(usize::from(index)).ok_or("undefined pixel")?);
        }
        if pixels.chunks_exact(cells).all(|page| page == &pixels[..cells]) {
            ends.truncate(1);
            pixels.truncate(cells);
        }
        Ok(Self { rect, pixels, ends, phase })
    }

    pub fn sample(&self, elapsed_ms: Option<u64>) -> (usize, Option<u64>) {
        let Some(ms) = elapsed_ms.filter(|_| self.ends.len() > 1) else { return (0, None) };
        let period = self.ends[self.ends.len() - 1];
        let at = (ms % period + self.phase) % period;
        let frame = self.ends.partition_point(|&end| end <= at);
        (frame, Some(self.ends[frame] - at))
    }

    #[cfg(any(windows, test))]
    pub(crate) fn frame(&self, index: usize) -> &[u32] {
        let n = self.pixels.len() / self.ends.len();
        &self.pixels[index * n..(index + 1) * n]
    }
}

pub struct Draw<'a> {
    pub rect: [i32; 4],
    pub rgb: u32,
    pub label: Option<(i32, i32, &'a str)>,
}

pub fn parse(input: &str) -> Result<Vec<Draw<'_>>, &'static str> {
    Ok(picture(input, Protocol::Paint)?.draws)
}

pub fn picture(input: &str, protocol: Protocol) -> Result<Picture<'_>, &'static str> {
    if input.len() > MAX_BYTES {
        return Err("scene too large");
    }
    let mut lines = input.lines();
    if lines.next() != Some("scene-v1 560 360") {
        return Err("unknown scene");
    }
    let mut draws = Vec::new();
    let mut hits = Regions::default();
    let mut sprites: Vec<Sprite> = Vec::new();
    for (index, line) in lines.enumerate() {
        if index == 8192 {
            return Err("too many commands");
        }
        let mut words = line.splitn(9, ' ');
        let op = words.next();
        if op == Some("wheel") && protocol == Protocol::Animated {
            if draws.is_empty() || hits.wheel.is_some() {
                return Err("unexpected wheel");
            }
            let up = token(words.next().ok_or("missing wheel target")?)?;
            let down = token(words.next().ok_or("missing wheel target")?)?;
            if words.next().is_some() {
                return Err("extra wheel argument");
            }
            hits.wheel = Some([up, down]);
            continue;
        }
        let number =
            |v: Option<&str>| v.and_then(|s| s.parse::<u16>().ok()).map(i32::from).ok_or("invalid number");
        let [x, y, w, h] =
            [number(words.next())?, number(words.next())?, number(words.next())?, number(words.next())?];
        if w == 0 || h == 0 || x + w > W || y + h > H {
            return Err("outside the surface");
        }
        let rect = [x, y, x + w, y + h];
        if op == Some("sprite") && protocol == Protocol::Animated {
            if draws.is_empty()
                || sprites.len() >= MAX_SPRITES
                || sprites.iter().any(|s| intersects(s.rect, rect))
            {
                return Err("unexpected sprite");
            }
            sprites.push(Sprite::parse(rect, &mut words)?);
            continue;
        }
        if op == Some("hit") && protocol != Protocol::Paint {
            if draws.is_empty() {
                return Err("missing background");
            }
            hits.add(rect, words.next().ok_or("missing hit token")?)?;
            if words.next().is_some() {
                return Err("unexpected hit argument");
            }
            continue;
        }
        let rgb = color(words.next().ok_or("missing color")?)?;
        let label = match op {
            Some("fill") if words.next().is_none() => None,
            Some("text") => {
                let size = number(words.next())?;
                let weight = number(words.next())?;
                let text = words.next().ok_or("missing text")?;
                if !(10..=36).contains(&size)
                    || !matches!(weight, 400 | 600)
                    || text.is_empty()
                    || text.len() > 512
                    || text.chars().any(char::is_control)
                {
                    return Err("invalid label");
                }
                Some((size, weight, text))
            }
            _ => return Err("unknown command"),
        };
        if draws.is_empty() && ([x, y, w, h] != [0, 0, W, H] || label.is_some()) {
            return Err("missing background");
        }
        draws.push(Draw { rect, rgb, label });
    }
    if draws.is_empty() {
        return Err("empty scene");
    }
    if hits.wheel.into_iter().flatten().any(|token| token != 0 && hits.rect(token).is_none()) {
        return Err("undeclared wheel target");
    }
    Ok(Picture { draws, hits, sprites })
}

#[cfg(test)]
mod tests {
    use super::*;
    const BASE: &str = "scene-v1 560 360\nfill 0 0 560 360 #123456\n";

    #[test]
    fn rejects_incomplete_out_of_bounds_and_non_paint_input() {
        for invalid in ["fill 0 0 1 1 #123456", "scene-v1 560 360\nfill 0 0 10 10 #123456"] {
            assert!(parse(invalid).is_err());
        }
        for invalid in
            ["fill 559 0 2 1 #123456", "text 1 2 100 14 #123456 14 400 A\0B", "plan 1 0 1 1 #123456"]
        {
            assert!(parse(&format!("{BASE}{invalid}")).is_err());
        }
    }

    #[test]
    fn retains_unicode_and_spaces() {
        let source = format!("{BASE}text 0 0 160 24 #abcdef 14 600 ✓   Delivered");
        assert_eq!(parse(&source).unwrap()[1].label, Some((14, 600, "✓   Delivered")));
    }

    #[test]
    fn only_interactive_scenes_accept_regions_and_they_do_not_add_paint() {
        let input = format!("{BASE}hit 8 36 30 10 64\nhit 38 36 522 10 1");
        assert!(parse(&input).is_err());
        let frame = picture(&input, Protocol::Interactive).unwrap();
        assert_eq!(frame.draws.len(), 1);
        assert_eq!(frame.hits.at(8, 36), Some(64));
        assert_eq!(frame.hits.at(37, 45), Some(64));
        assert_eq!(frame.hits.at(38, 36), Some(1));
        assert_eq!(frame.hits.at(560, 37), None);
        assert_eq!(frame.hits.at(36, 46), None);
    }

    #[test]
    fn timing_samples_use_the_phase_and_skip_missed_beats() {
        let input = format!(
            "{BASE}sprite 0 0 2 1 70 60,100,80 #ff0000,#0000ff ABBAAA\nsprite 2 0 1 1 0 60,60 #123456 AA"
        );
        for old in [Protocol::Paint, Protocol::Interactive] {
            assert!(picture(&input, old).is_err());
        }
        let frame = picture(&input, Protocol::Animated).unwrap();
        let s = &frame.sprites[0];
        assert_eq!(s.sample(None), (0, None));
        assert_eq!(s.sample(Some(0)), (1, Some(90)));
        assert_eq!(s.frame(1), &[0x0000ff, 0xff0000]);
        assert_eq!(s.sample(Some(89)), (1, Some(1)));
        assert_eq!(s.sample(Some(90)), (2, Some(80)));
        assert_eq!(s.sample(Some(240 * 900 + 170)), (0, Some(60)));
        assert_eq!(frame.sprites[1].sample(Some(10)), (0, None));
    }

    #[test]
    fn supports_the_full_palette_and_three_bounded_strips() {
        let colors = (0..64u32).map(|i| format!("#{i:06x}")).collect::<Vec<_>>().join(",");
        let alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let input = format!("{BASE}sprite 0 40 64 1 65535 5000 {colors} {alphabet}");
        let frame = picture(&input, Protocol::Animated).unwrap();
        assert_eq!(frame.sprites[0].frame(0), &(0..64u32).collect::<Vec<_>>()[..]);
        let strip = "A".repeat(84 * 80 * 11) + "B".repeat(84 * 80).as_str();
        let mut input = BASE.to_string();
        for x in [0, 84, 168] {
            input += &format!(
                "sprite {x} 45 84 80 0 60,60,60,60,60,60,60,60,60,60,60,60 #ffccdd,#413e52 {strip}\n"
            );
        }
        assert_eq!(picture(&input, Protocol::Animated).unwrap().sprites.len(), 3);
        input += "sprite 0 0 1 1 0 200 #ffffff A";
        assert!(picture(&input, Protocol::Animated).is_err());
    }

    #[test]
    fn rejects_invalid_sprite_geometry_timing_palette_and_pixels() {
        for line in [
            "0 0 1 1 0 59 #111111 A",
            "0 0 1 1 0 5001 #111111 A",
            "0 0 1 1 0 60,60,60,60,60,60,60,60,60,60,60,60,60 #111111 AAAAAAAAAAAAA",
            "0 0 1 1 65536 100 #111111 A",
            "0 0 1 1 0 60,60 #111111 A",
            "0 0 1 1 0 60 #111111 B",
            "0 0 1 1 0 60 #111111 /",
            "0 0 1 1 0 60 #111111 A A",
            "0 0 1 1 0 60 #11111g A",
            "524 0 1 1 0 60 #111111 A",
            "0 0 2 1 0 60 #111111 AA\nsprite 1 0 1 1 0 60 #222222 A",
            &format!("0 0 85 1 0 60 #ffffff {}", "A".repeat(85)),
            &format!("0 0 1 81 0 60 #ffffff {}", "A".repeat(81)),
            &format!("0 0 1 1 0 60 {}#111111 A", "#ffffff,".repeat(64)),
        ] {
            assert!(picture(&format!("{BASE}sprite {line}"), Protocol::Animated).is_err(), "{line}");
        }
    }

    #[test]
    fn wheel_references_only_declared_targets_in_version_three() {
        let input = format!("{BASE}wheel 0 64\nhit 1 1 1 1 64");
        assert!(picture(&input, Protocol::Animated).is_ok());
        for old in [Protocol::Paint, Protocol::Interactive] {
            assert!(picture(&input, old).is_err());
        }
        for line in ["wheel 0 3", "wheel 00 1", "wheel 1 0 0", "wheel 1", "wheel 1 0\nwheel 0 1"] {
            assert!(picture(&format!("{BASE}hit 1 1 1 1 1\n{line}"), Protocol::Animated).is_err(), "{line}");
        }
    }

    #[test]
    fn rejects_malformed_ambiguous_and_reserved_targets() {
        assert!(
            picture("scene-v1 560 360\nhit 1 2 3 4 1\nfill 0 0 560 360 #112233", Protocol::Interactive)
                .is_err()
        );
        for line in [
            "hit 0 0 20 20 0",
            "hit 0 0 20 20 01",
            "hit 0 0 20 20 +1",
            "hit 0 0 20 20 65",
            "hit 0 0 20 20",
            "hit 0 0 20 20 1 extra",
            "hit 0 0 0 1 1",
            "hit 0 359 20 2 1",
            "hit 523 35 2 2 1",
            "hit 1 1 2 2 1\nhit 2 2 10 10 2",
            "hit 1 1 2 2 1\nhit 5 5 1 1 1",
        ] {
            assert!(picture(&format!("{BASE}{line}"), Protocol::Interactive).is_err(), "{line}");
        }
        let mut full = BASE.to_string();
        for i in 1..=64 {
            full += &format!("hit {i} 0 1 1 {i}\n");
        }
        assert_eq!(picture(&full, Protocol::Interactive).unwrap().hits.at(64, 0), Some(64));
        let limit = format!("{BASE}{}hit 0 0 1 1 1", "fill 0 0 1 1 #121212\n".repeat(8191));
        assert!(picture(&limit, Protocol::Interactive).is_err());
    }
}
