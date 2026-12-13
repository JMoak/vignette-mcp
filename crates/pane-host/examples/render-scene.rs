//! Offline fixture export. The pane host has no scene file, capture or export commands.
#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use pane_host::{
        scene,
        win32::{Frame, H, W},
    };
    use std::fs::File;
    use std::io::{Read, Write};
    let mut args: Vec<_> = std::env::args_os().skip(1).collect();
    let elapsed = match args.first().and_then(|v| v.to_str()).and_then(|s| s.strip_prefix("--at-ms=")) {
        Some(value) => {
            let ms = value.parse::<u64>()?;
            args.remove(0);
            Some(ms)
        }
        None => None,
    };
    if args.is_empty() || !args.len().is_multiple_of(2) {
        return Err("expected pairs of input.scene output.bmp".into());
    }
    for pair in args.as_chunks::<2>().0 {
        let mut input = String::new();
        File::open(&pair[0])?.take(scene::MAX_BYTES as u64 + 1).read_to_string(&mut input)?;
        let picture = scene::picture(&input, scene::Protocol::Animated)?;
        let frame = Frame::draw(&picture.draws)?.with_sprites(picture.sprites, elapsed)?;
        let size = frame.pixels().len() as i32;
        let mut file = File::create_new(&pair[1])?;
        file.write_all(b"BM")?;
        for word in [54 + size, 0, 54, 40, W, -H, (32 << 16) | 1, 0, size, 0, 0, 0, 0] {
            file.write_all(&word.to_le_bytes())?;
        }
        file.write_all(frame.pixels())?;
    }
    Ok(())
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Offscreen export requires Windows.");
    std::process::exit(1);
}
