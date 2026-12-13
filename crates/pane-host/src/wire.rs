use crate::scene::{self, MAX_BYTES, Picture, Protocol};
use std::io::{self, BufRead, Read};

pub struct Packet {
    pub generation: u64,
    pub bytes: Vec<u8>,
}

impl Packet {
    pub fn read(input: &mut impl BufRead) -> io::Result<Option<Self>> {
        let mut header = String::new();
        if (&mut *input).take(64).read_line(&mut header)? == 0 {
            return Ok(None);
        }
        let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid frame header");
        let header = header.strip_suffix('\n').and_then(|h| h.strip_prefix("frame ")).ok_or_else(invalid)?;
        let (id, length) = header.split_once(' ').ok_or_else(invalid)?;
        let generation = id.parse::<u64>().ok().filter(|id| *id > 0).ok_or_else(invalid)?;
        let count =
            length.parse::<usize>().ok().filter(|n| (1..=MAX_BYTES).contains(n)).ok_or_else(invalid)?;
        let mut bytes = vec![0; count];
        input.read_exact(&mut bytes)?;
        Ok(Some(Self { generation, bytes }))
    }
    pub fn accepted(&self, current: u64) -> Result<Vec<crate::scene::Draw<'_>>, &'static str> {
        Ok(self.picture(current, Protocol::Paint)?.draws)
    }
    pub fn picture(&self, current: u64, protocol: Protocol) -> Result<Picture<'_>, &'static str> {
        if self.generation <= current {
            return Err("stale");
        }
        let text = std::str::from_utf8(&self.bytes).map_err(|_| "invalid")?;
        scene::picture(text, protocol).map_err(|_| "invalid")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn frame_lengths_bound_the_stream() {
        for input in ["frame 1 262145\n", "frame 0 3\nabc", "frame 1 4\nabc", "frame 1 1", "plan 1 4\nabcd"] {
            assert!(Packet::read(&mut input.as_bytes()).is_err());
        }
    }

    #[test]
    fn a_bad_or_old_frame_cannot_replace_the_last_good_picture() {
        let scene = "scene-v1 560 360\nfill 0 0 560 360 #123456\ntext 0 0 120 24 #abcdef 14 600 ✓";
        let bytes = format!("frame 2 1\n!frame 1 {}\n{scene}frame 2 {}\n{scene}", scene.len(), scene.len());
        let mut input = bytes.as_bytes();
        assert_eq!(Packet::read(&mut input).unwrap().unwrap().accepted(1).err(), Some("invalid"));
        assert_eq!(Packet::read(&mut input).unwrap().unwrap().accepted(1).err(), Some("stale"));
        assert!(Packet::read(&mut input).unwrap().unwrap().accepted(1).is_ok());
        assert!(Packet::read(&mut input).unwrap().is_none());
    }

    #[test]
    fn region_frames_require_both_opt_in_and_a_fresh_generation() {
        let bytes = b"scene-v1 560 360\nfill 0 0 560 360 #112233\nhit 1 1 8 8 1".to_vec();
        let frame = Packet { generation: 4, bytes };
        assert_eq!(frame.accepted(3).err(), Some("invalid"));
        assert_eq!(frame.picture(4, Protocol::Interactive).err(), Some("stale"));
        assert_eq!(frame.picture(3, Protocol::Interactive).unwrap().hits.at(2, 2), Some(1));
    }
}
