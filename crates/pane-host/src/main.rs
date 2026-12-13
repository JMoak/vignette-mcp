#[cfg(windows)]
mod motion;

#[cfg(not(windows))]
fn main() {
    eprintln!("The native pane host requires Windows.");
    std::process::exit(1);
}

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use pane_host::scene::Protocol;
    use pane_host::{
        win32::{self, Frame, Pane, Wake},
        wire::Packet,
    };
    use std::sync::mpsc::{self, TryRecvError};
    use std::{env, io};
    let args = env::args().skip(1).collect::<Vec<_>>();
    let (protocol, reduced, bounds) = options(&args)
        .ok_or("expected --protocol=1 or --protocol=2|3 [--reduced-motion] [--bounds=x,y,w,h]")?;
    let version = match protocol {
        Protocol::Paint => 1,
        Protocol::Interactive => 2,
        Protocol::Animated => 3,
    };
    let executable = env::current_exe()?;
    let mover = executable.with_file_name(mover_name(&executable));
    if !mover.is_file() {
        return Err("missing adjacent pane mover".into());
    }
    let wake = Wake::new()?;
    let notice = wake.clone();
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut input = io::stdin().lock();
        loop {
            let packet = Packet::read(&mut input);
            let done = !matches!(packet, Ok(Some(_)));
            if tx.send(packet).is_err() {
                break;
            }
            notice.notify();
            if done {
                break;
            }
        }
    });
    let origin = std::time::Instant::now();
    let elapsed = || origin.elapsed().as_millis() as u64;
    let play = protocol == Protocol::Animated && !reduced;
    println!("ready {version}");
    let mut current = 0;
    let mut pane: Option<Pane> = None;
    loop {
        if let Some(window) = &mut pane
            && protocol != Protocol::Paint
        {
            window.dispatch_presses(|generation, token| println!("pressed {generation} {token}"))?;
        } else {
            win32::dispatch();
        }
        if pane.as_ref().is_some_and(Pane::closed) {
            break;
        }
        let packet = match rx.try_recv() {
            Ok(packet) => match packet? {
                Some(frame) => frame,
                None => break,
            },
            Err(TryRecvError::Empty) => {
                let delay = match &mut pane {
                    Some(window) if play => window.animate(elapsed())?,
                    _ => None,
                };
                wake.wait(delay)?;
                continue;
            }
            Err(TryRecvError::Disconnected) => return Err("reader failed".into()),
        };
        let picture = match packet.picture(current, protocol) {
            Ok(picture) => picture,
            Err(reason) => {
                if let Some(window) = &pane {
                    window.verify()?;
                }
                println!("rejected {} {reason}", packet.generation);
                continue;
            }
        };
        if let Some(window) = &mut pane {
            window.redraw_with_sprites(&picture.draws, picture.sprites, play.then(elapsed))?;
        } else {
            let next =
                Frame::draw_at(&picture.draws, bounds)?.with_sprites(picture.sprites, play.then(elapsed))?;
            let window = if reduced { Pane::at_rest(next)? } else { Pane::open(next)? };
            let result = motion::arrive(&mover, &window, reduced);
            if window.closed() {
                break;
            }
            let facts = result?;
            window.verify_landing()?;
            println!("{facts}");
            pane = Some(window);
        }
        current = packet.generation;
        println!("presented {current}");
        if let Some(window) = &mut pane
            && protocol != Protocol::Paint
        {
            window.presented(current, picture.hits);
        }
    }
    drop(pane);
    println!("closed {current}");
    Ok(())
}

#[cfg(any(windows, test))]
fn options(args: &[String]) -> Option<(pane_host::scene::Protocol, bool, pane_host::bounds::Bounds)> {
    use pane_host::{bounds::Bounds, scene::Protocol};
    let (protocol, rest) = args.split_first()?;
    if protocol == "--protocol=1" && rest.is_empty() {
        return Some((Protocol::Paint, false, Bounds::DEFAULT));
    }
    let protocol = match protocol.as_str() {
        "--protocol=2" => Protocol::Interactive,
        "--protocol=3" => Protocol::Animated,
        _ => return None,
    };
    let reduced = rest.first().is_some_and(|s| s == "--reduced-motion");
    let bounds = match &rest[usize::from(reduced)..] {
        [] => Bounds::DEFAULT,
        [spec] => Bounds::parse(spec.strip_prefix("--bounds=")?)?,
        _ => return None,
    };
    Some((protocol, reduced, bounds))
}

#[cfg(any(windows, test))]
fn mover_name(executable: &std::path::Path) -> &'static str {
    if executable.file_name().is_some_and(|name| name.eq_ignore_ascii_case("kw-pane-host-windows-x64.exe")) {
        "kw-panes-mover-windows-x64.exe"
    } else {
        "kw-panes-mover.exe"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reduced_motion_requires_a_version_two_launch() {
        let parse = |s: &str| {
            options(&s.split(' ').map(str::to_owned).collect::<Vec<_>>()).map(|(_, reduced, _)| reduced)
        };
        assert_eq!(parse("--protocol=1"), Some(false));
        assert_eq!(parse("--protocol=2"), Some(false));
        assert_eq!(parse("--protocol=2 --reduced-motion"), Some(true));
        assert_eq!(parse("--protocol=1 --reduced-motion"), None);
        assert_eq!(parse("--protocol=2 --reduced-motion extra"), None);
        assert_eq!(parse("--protocol=2 --unknown"), None);
        assert_eq!(parse("--protocol=2 --bounds=-381,25,700,450"), Some(false));
        assert_eq!(parse("--protocol=2 --reduced-motion --bounds=0,-2,560,360"), Some(true));
        assert_eq!(parse("--protocol=1 --bounds=0,0,560,360"), None);
        assert_eq!(parse("--protocol=2 --bounds=0,0,560,360 --reduced-motion"), None);
        assert_eq!(parse("--protocol=2 --bounds=0,0,560,360 --bounds=0,0,560,360"), None);
        assert_eq!(parse("--protocol=2 --bounds=0,0,560,359"), None);
    }

    #[test]
    fn matches_the_development_asset_or_the_installed_binary() {
        assert_eq!(
            mover_name("sidecars/kw-pane-host-windows-x64.exe".as_ref()),
            "kw-panes-mover-windows-x64.exe"
        );
        assert_eq!(mover_name("sidecars/kw-pane-host.exe".as_ref()), "kw-panes-mover.exe");
    }
}
