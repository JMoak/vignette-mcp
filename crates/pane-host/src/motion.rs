use pane_host::{
    bounds::Bounds,
    win32::{self, Pane, Wake},
};
use std::os::windows::process::CommandExt;
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

pub fn arrive(
    path: &std::path::Path,
    pane: &Pane,
    reduced: bool,
) -> Result<String, Box<dyn std::error::Error>> {
    let hwnd = pane.handle();
    let wake = Wake::new()?;
    let notice = wake.clone();
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command, Stdio};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    let mut child = Command::new(path.canonicalize()?)
        .creation_flags(CREATE_NO_WINDOW)
        .arg("--protocol=2")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut input = child.stdin.take().ok_or("missing mover input")?;
    let output = child.stdout.take().ok_or("missing mover output")?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(output).lines().map_while(std::result::Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
            notice.notify();
        }
        drop(tx);
        notice.notify();
    });
    let result = (|| -> Result<String, Box<dyn std::error::Error>> {
        let deadline = Instant::now() + Duration::from_secs(6);
        let receive = || -> Result<String, Box<dyn std::error::Error>> {
            while Instant::now() < deadline {
                win32::dispatch();
                if pane.closed() {
                    return Err("dismissed".into());
                }
                match rx.try_recv() {
                    Ok(line) => return Ok(line),
                    Err(mpsc::TryRecvError::Disconnected) => {
                        return Err("mover disconnected".into());
                    }
                    Err(mpsc::TryRecvError::Empty) => {
                        wake.wait(Some(deadline.saturating_duration_since(Instant::now())))?
                    }
                }
            }
            Err("mover timeout".into())
        };
        let greeting = receive()?;
        if greeting != format!("ready 2 {} scaled", std::process::id()) {
            return Err(greeting.into());
        }
        let capabilities = receive()?;
        if !capabilities.starts_with("knows ") {
            return Err(capabilities.into());
        }
        let bounds = pane.bounds();
        let [width, height] = bounds.size();
        writeln!(input, "painted {hwnd} {width},{height}")?;
        writeln!(input, "{}", plan(&hwnd, reduced, bounds))?;
        let landed = receive()?;
        if landed != "settled 1" {
            return Err(landed.into());
        }
        writeln!(input, "facts")?;
        let facts = receive()?;
        if !facts.starts_with("facts frames=") {
            return Err(facts.into());
        }
        Ok(facts)
    })();
    drop(input);
    let deadline = Instant::now() + Duration::from_secs(2);
    while child.try_wait()?.is_none() {
        if Instant::now() >= deadline {
            child.kill()?;
            child.wait()?;
            return Err("mover failed to close".into());
        }
        win32::dispatch();
        wake.wait(Some(Duration::from_millis(8)))?;
    }
    if !child.wait()?.success() && result.is_ok() {
        return Err("mover exited with an error".into());
    }
    result
}

fn plan(hwnd: &str, reduced: bool, bounds: Bounds) -> String {
    let [x0, y0] = bounds.origin(reduced);
    let [x, y] = bounds.seat();
    let [w, h] = bounds.size();
    let effect = if reduced { "fade=100,0" } else { "spring=240,5;arrive=lift,16,110" };
    format!("plan 1 {hwnd}@{x0},{y0},{w},{h}>{x},{y},{w},{h};{effect}")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn movement_and_stillness_share_the_requested_seat() {
        let b = Bounds::parse("-612,10,700,450").unwrap();
        assert_eq!(plan("3d", true, b), "plan 1 3d@-612,10,700,450>-612,10,700,450;fade=100,0");
        assert!(plan("3d", false, b).starts_with("plan 1 3d@-676,34,700,450>-612,10,700,450;spring="));
    }

    #[test]
    fn reduced_motion_reveals_in_place_without_travel_or_a_fade_interval() {
        assert_eq!(plan("1f", true, Bounds::DEFAULT), "plan 1 1f@96,48,1120,720>96,48,1120,720;fade=100,0");
        assert!(plan("1f", false, Bounds::DEFAULT).ends_with(";spring=240,5;arrive=lift,16,110"));
    }
}
