//! The probe for a scaled live picture of an app's window (December 2026).
//!
//! It answers, on a real display, whether a helper started by an Electron app can hide the app's
//! pane windows while they keep painting, draw live DWM thumbnails of them scaled in a
//! click-through window of its own, and hand over from picture to real window without a flicker.
//! It is driven one command a line by `probe-main.cjs` (kept with the probe's records, not here),
//! which starts it as a child so that the windows it touches are its parent's, as for the mover.
//! Every answer ends with a line holding a single `.`.
//!
//! Built as an example of `panes-mover` so that it shares its pinned `windows-sys`:
//! `cargo build --release --example dwm_probe`.

use std::io::{self, BufRead, Write};
use std::ptr::{null, null_mut};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::Instant;

use windows_sys::Win32::Foundation::{COLORREF, GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DWM_THUMBNAIL_PROPERTIES, DWM_TIMING_INFO, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION,
    DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE, DWMWA_CLOAK, DWMWA_CLOAKED,
    DWMWA_TRANSITIONS_FORCEDISABLED, DwmFlush, DwmGetCompositionTimingInfo, DwmGetWindowAttribute,
    DwmRegisterThumbnail, DwmSetWindowAttribute, DwmUnregisterThumbnail, DwmUpdateThumbnailProperties,
};
use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, CreateSolidBrush, GetDC, GetPixel, ReleaseDC};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWL_EXSTYLE, GetClientRect,
    GetLayeredWindowAttributes, GetMessageW, GetWindowLongPtrW, GetWindowRect, HTTRANSPARENT, HWND_TOPMOST,
    LWA_ALPHA, LWA_COLORKEY, MA_NOACTIVATE, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW,
    RegisterClassExW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE,
    SWP_NOZORDER, SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage,
    WM_APP, WM_MOUSEACTIVATE, WM_NCHITTEST, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP, WindowFromPoint,
};

const SLOTS: usize = 16;
const KEY: COLORREF = 0x00FF_00FF;

fn main() {
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let host = Host::start();
    let mut probe = Probe { host, thumbs: [0; SLOTS], places: [None; SLOTS], marker: None };
    say(&format!("probe pid={} qpc_hz={}", std::process::id(), qpc_hz()));
    say(".");
    for line in io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let words: Vec<&str> = line.split_ascii_whitespace().collect();
        if words.first() == Some(&"quit") {
            break;
        }
        let answer = probe.obey(&words);
        say(&answer);
        say(".");
    }
    for slot in 0..SLOTS {
        probe.unthumb(slot);
    }
    probe.host.destroy();
}

fn say(text: &str) {
    let mut out = io::stdout().lock();
    let _ = writeln!(out, "{text}");
    let _ = out.flush();
}

struct Probe {
    host: Host,
    thumbs: [isize; SLOTS],
    places: [Option<(RECT, u8)>; SLOTS],
    // A small window of the app's, shown on the very refresh of each handover so that a
    // recording can find it.
    marker: Option<usize>,
}

impl Probe {
    fn obey(&mut self, words: &[&str]) -> String {
        let number = |index: usize| words.get(index).and_then(|word| word.parse::<i64>().ok());
        let window = |index: usize| {
            words
                .get(index)
                .and_then(|word| usize::from_str_radix(word, 16).ok())
                .map(|handle| handle as HWND)
        };
        match words {
            ["cloak", _, _] => cloak(window(1).unwrap(), number(2) == Some(1)),
            ["marker", _] => {
                self.marker = window(1).map(|marker| marker as usize);
                "marker".to_owned()
            }
            ["cloaked", _] => format!("cloaked {}", cloaked(window(1).unwrap())),
            ["alpha", _, _] => set_alpha(window(1).unwrap(), number(2).unwrap() as u8),
            ["getalpha", _] => get_alpha(window(1).unwrap()),
            ["transitions", _, _] => transitions(window(1).unwrap(), number(2) == Some(1)),
            ["frame", _] => frame_line(window(1).unwrap()),
            ["move", _, _, _] => {
                move_to(window(1).unwrap(), number(2).unwrap() as i32, number(3).unwrap() as i32)
            }
            ["host", variant, _, _, _, _] => {
                let rect = rect_of(number(2), number(3), number(4), number(5));
                self.host.create(variant, rect)
            }
            ["hostshow", _] => self.host.show(number(1) == Some(1)),
            ["hostfree"] => {
                for slot in 0..SLOTS {
                    self.unthumb(slot);
                }
                self.host.destroy()
            }
            ["thumb", _, _] => self.thumb(number(1).unwrap() as usize, window(2).unwrap()),
            ["unthumb", _] => {
                self.unthumb(number(1).unwrap() as usize);
                "unthumb".to_owned()
            }
            ["place", _, _, _, _, _, _, _] => {
                let slot = number(1).unwrap() as usize;
                let rect = rect_of(number(2), number(3), number(4), number(5));
                self.place(slot, rect, number(6).unwrap() as u8, number(7) == Some(1))
            }
            ["placeclient", _, _, _, _] => {
                let rect = client_on_screen(window(2).unwrap());
                let slot = number(1).unwrap() as usize;
                let placed = self.place(slot, rect, number(3).unwrap() as u8, number(4) == Some(1));
                format!(
                    "{placed} at={},{},{},{}",
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top
                )
            }
            ["sample", _, points @ ..] => sample(number(1).unwrap() as u64, &pairs(points)),
            ["wfp", _, _] => window_from_point(number(1).unwrap() as i32, number(2).unwrap() as i32),
            ["bench", _, _] => self.bench(number(1).unwrap() as u64, number(2).unwrap() as usize),
            ["handover", _, _, method, mode, _, _] => {
                let target = (number(5).unwrap() as i32, number(6).unwrap() as i32);
                self.handover(number(1).unwrap() as usize, window(2).unwrap(), method, mode, target)
            }
            ["takeover", _, _, method, mode, _, _] => {
                let away = (number(5).unwrap() as i32, number(6).unwrap() as i32);
                self.takeover(number(1).unwrap() as usize, window(2).unwrap(), method, mode, away)
            }
            ["qpc"] => format!("qpc {}", qpc_us()),
            ["timing"] => timing_line(),
            ["idle", _] => idle(number(1).unwrap() as u64),
            _ => format!("unknown {}", words.join(" ")),
        }
    }

    fn mark(&self, on: bool) {
        if let Some(marker) = self.marker {
            let _ = set_alpha(marker as HWND, if on { 255 } else { 0 });
        }
    }

    fn thumb(&mut self, slot: usize, source: HWND) -> String {
        self.unthumb(slot);
        let Some(host) = self.host.window() else { return "thumb no-host".to_owned() };
        let mut id = 0isize;
        let started = Instant::now();
        let result = unsafe { DwmRegisterThumbnail(host, source, &mut id) };
        if result >= 0 {
            self.thumbs[slot] = id;
        }
        format!("thumb {slot} hr={result:08x} id={id} took_us={}", started.elapsed().as_micros())
    }

    fn unthumb(&mut self, slot: usize) {
        if self.thumbs[slot] != 0 {
            unsafe { DwmUnregisterThumbnail(self.thumbs[slot]) };
            self.thumbs[slot] = 0;
            self.places[slot] = None;
        }
    }

    // A rect in screen pixels; the host's client area starts where the host does.
    fn place(&mut self, slot: usize, screen: RECT, opacity: u8, visible: bool) -> String {
        let result = self.update(slot, screen, opacity, visible);
        self.places[slot] = Some((screen, opacity));
        format!("place {slot} hr={result:08x}")
    }

    fn update(&self, slot: usize, screen: RECT, opacity: u8, visible: bool) -> i32 {
        let origin = self.host.origin();
        let destination = RECT {
            left: screen.left - origin.x,
            top: screen.top - origin.y,
            right: screen.right - origin.x,
            bottom: screen.bottom - origin.y,
        };
        let properties = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION
                | DWM_TNP_OPACITY
                | DWM_TNP_VISIBLE
                | DWM_TNP_SOURCECLIENTAREAONLY,
            rcDestination: destination,
            rcSource: RECT::default(),
            opacity,
            fVisible: i32::from(visible),
            fSourceClientAreaOnly: 1,
        };
        unsafe { DwmUpdateThumbnailProperties(self.thumbs[slot], &properties) }
    }

    // Every placed thumbnail breathes between 86% and 100% of its placed rect about its centre,
    // once every 600 ms, updated once a refresh.
    fn bench(&self, ms: u64, _unused: usize) -> String {
        let placed: Vec<(usize, RECT)> =
            (0..SLOTS).filter_map(|slot| self.places[slot].map(|(rect, _)| (slot, rect))).collect();
        let before = timing();
        let started = Instant::now();
        let mut previous = None::<Instant>;
        let (mut frames, mut late, mut worst_gap, mut issue_total, mut issue_worst) =
            (0u64, 0u64, 0u128, 0u128, 0u128);
        let refresh_us = refresh_us(&before);
        while started.elapsed().as_millis() < u128::from(ms) {
            unsafe { DwmFlush() };
            let now = Instant::now();
            if let Some(previous) = previous {
                let gap = now.duration_since(previous).as_micros();
                worst_gap = worst_gap.max(gap);
                late += ((gap as u64 + refresh_us / 2) / refresh_us).saturating_sub(1);
            }
            previous = Some(now);
            let t = started.elapsed().as_secs_f64();
            let scale = 0.86 + 0.14 * (0.5 - 0.5 * (std::f64::consts::TAU * t / 0.6).cos());
            let issuing = Instant::now();
            for (slot, rect) in &placed {
                let _ = self.update(*slot, scaled(*rect, scale), 255, true);
            }
            let took = issuing.elapsed().as_micros();
            issue_total += took;
            issue_worst = issue_worst.max(took);
            frames += 1;
        }
        for (slot, rect) in &placed {
            let _ = self.update(*slot, *rect, 255, true);
        }
        let after = timing();
        format!(
            "bench thumbs={} frames={frames} late={late} worst_gap_us={worst_gap} mean_issue_us={} worst_issue_us={issue_worst}\n{}",
            placed.len(),
            issue_total / u128::from(frames.max(1)),
            timing_delta(&before, &after)
        )
    }

    // The real window is revealed and the picture taken away, on one refresh (`same`) or with
    // the real window first and the picture one refresh later (`stagger`).
    fn handover(&self, slot: usize, real: HWND, method: &str, mode: &str, to: (i32, i32)) -> String {
        let Some((rect, opacity)) = self.places[slot] else { return "handover no-place".to_owned() };
        unsafe { DwmFlush() };
        let at = qpc_us();
        self.mark(true);
        let revealed = reveal(real, method, to, true);
        if mode == "stagger" {
            unsafe { DwmFlush() };
        }
        let hidden = self.update(slot, rect, opacity, false);
        format!("handover qpc_us={at} took_us={} reveal={revealed} hide={hidden:08x}", qpc_us() - at)
    }

    // The reverse: the picture shown, and the real window hidden on the same or the next refresh.
    fn takeover(&self, slot: usize, real: HWND, method: &str, mode: &str, away: (i32, i32)) -> String {
        let Some((rect, opacity)) = self.places[slot] else { return "takeover no-place".to_owned() };
        unsafe { DwmFlush() };
        let at = qpc_us();
        self.mark(false);
        let shown = self.update(slot, rect, opacity, true);
        if mode == "stagger" {
            unsafe { DwmFlush() };
        }
        let hidden = reveal(real, method, away, false);
        format!("takeover qpc_us={at} took_us={} show={shown:08x} hide={hidden}", qpc_us() - at)
    }
}

fn reveal(real: HWND, method: &str, place: (i32, i32), show: bool) -> String {
    match method {
        "cloak" => cloak(real, !show),
        "alpha" => set_alpha(real, if show { 255 } else { 0 }),
        "move" => move_to(real, place.0, place.1),
        _ => "none".to_owned(),
    }
}

fn cloak(window: HWND, on: bool) -> String {
    let value: i32 = i32::from(on);
    let result = unsafe {
        DwmSetWindowAttribute(window, DWMWA_CLOAK as u32, (&raw const value).cast(), size_of::<i32>() as u32)
    };
    format!("cloak hr={result:08x} cloaked={}", cloaked(window))
}

fn cloaked(window: HWND) -> u32 {
    let mut value: u32 = 0;
    let result = unsafe {
        DwmGetWindowAttribute(window, DWMWA_CLOAKED as u32, (&raw mut value).cast(), size_of::<u32>() as u32)
    };
    if result < 0 { u32::MAX } else { value }
}

fn transitions(window: HWND, disabled: bool) -> String {
    let value: i32 = i32::from(disabled);
    let result = unsafe {
        DwmSetWindowAttribute(
            window,
            DWMWA_TRANSITIONS_FORCEDISABLED as u32,
            (&raw const value).cast(),
            size_of::<i32>() as u32,
        )
    };
    format!("transitions hr={result:08x}")
}

fn set_alpha(window: HWND, alpha: u8) -> String {
    let style = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) };
    let layered = style & WS_EX_LAYERED as isize != 0;
    if !layered {
        unsafe { SetWindowLongPtrW(window, GWL_EXSTYLE, style | WS_EX_LAYERED as isize) };
    }
    let started = Instant::now();
    let done = unsafe { SetLayeredWindowAttributes(window, 0, alpha, LWA_ALPHA) } != 0;
    let error = if done { 0 } else { unsafe { GetLastError() } };
    format!("alpha ok={done} error={error} was_layered={layered} took_us={}", started.elapsed().as_micros())
}

fn get_alpha(window: HWND) -> String {
    let (mut key, mut alpha, mut flags) = (0u32, 0u8, 0u32);
    let done = unsafe { GetLayeredWindowAttributes(window, &mut key, &mut alpha, &mut flags) } != 0;
    let style = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) };
    format!("getalpha ok={done} alpha={alpha} flags={flags} exstyle={style:08x}")
}

fn move_to(window: HWND, x: i32, y: i32) -> String {
    let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOACTIVATE;
    let done = unsafe { SetWindowPos(window, null_mut(), x, y, 0, 0, flags) } != 0;
    format!("move ok={done}")
}

fn frame_line(window: HWND) -> String {
    let (mut outer, mut client) = (RECT::default(), RECT::default());
    unsafe { GetWindowRect(window, &mut outer) };
    unsafe { GetClientRect(window, &mut client) };
    let on_screen = client_on_screen(window);
    format!(
        "frame window={},{},{},{} client={}x{} client_at={},{} cloaked={}",
        outer.left,
        outer.top,
        outer.right - outer.left,
        outer.bottom - outer.top,
        client.right,
        client.bottom,
        on_screen.left,
        on_screen.top,
        cloaked(window)
    )
}

fn client_on_screen(window: HWND) -> RECT {
    let mut client = RECT::default();
    unsafe { GetClientRect(window, &mut client) };
    let mut corner = POINT { x: 0, y: 0 };
    unsafe { ClientToScreen(window, &mut corner) };
    RECT { left: corner.x, top: corner.y, right: corner.x + client.right, bottom: corner.y + client.bottom }
}

fn window_from_point(x: i32, y: i32) -> String {
    let found = unsafe { WindowFromPoint(POINT { x, y }) };
    format!("wfp {:x}", found as usize)
}

// Each refresh, the colour of the screen at each point, as rrggbb, with the time.
fn sample(ms: u64, points: &[(i32, i32)]) -> String {
    let screen = unsafe { GetDC(null_mut()) };
    let started = Instant::now();
    let mut lines = Vec::new();
    while started.elapsed().as_millis() < u128::from(ms) {
        unsafe { DwmFlush() };
        let at = started.elapsed().as_micros();
        let colours: Vec<String> = points
            .iter()
            .map(|(x, y)| {
                let bgr = unsafe { GetPixel(screen, *x, *y) };
                format!("{:02x}{:02x}{:02x}", bgr & 0xff, (bgr >> 8) & 0xff, (bgr >> 16) & 0xff)
            })
            .collect();
        lines.push(format!("s {at} {}", colours.join(" ")));
    }
    unsafe { ReleaseDC(null_mut(), screen) };
    lines.join("\n")
}

fn idle(ms: u64) -> String {
    let before = timing();
    thread::sleep(std::time::Duration::from_millis(ms));
    format!("idle\n{}", timing_delta(&before, &timing()))
}

fn pairs(words: &[&str]) -> Vec<(i32, i32)> {
    words
        .chunks(2)
        .filter_map(|pair| Some((pair.first()?.parse().ok()?, pair.get(1)?.parse().ok()?)))
        .collect()
}

fn rect_of(x: Option<i64>, y: Option<i64>, w: Option<i64>, h: Option<i64>) -> RECT {
    let (x, y, w, h) = (x.unwrap() as i32, y.unwrap() as i32, w.unwrap() as i32, h.unwrap() as i32);
    RECT { left: x, top: y, right: x + w, bottom: y + h }
}

fn scaled(rect: RECT, scale: f64) -> RECT {
    let (cx, cy) = (f64::from(rect.left + rect.right) / 2.0, f64::from(rect.top + rect.bottom) / 2.0);
    let (w, h) = (f64::from(rect.right - rect.left) * scale, f64::from(rect.bottom - rect.top) * scale);
    RECT {
        left: (cx - w / 2.0).round() as i32,
        top: (cy - h / 2.0).round() as i32,
        right: (cx + w / 2.0).round() as i32,
        bottom: (cy + h / 2.0).round() as i32,
    }
}

fn qpc_hz() -> i64 {
    let mut hz = 0;
    unsafe { QueryPerformanceFrequency(&mut hz) };
    hz
}

fn qpc_us() -> i64 {
    let mut count = 0;
    unsafe { QueryPerformanceCounter(&mut count) };
    (i128::from(count) * 1_000_000 / i128::from(qpc_hz())) as i64
}

fn timing() -> DWM_TIMING_INFO {
    let mut info = DWM_TIMING_INFO { cbSize: size_of::<DWM_TIMING_INFO>() as u32, ..Default::default() };
    unsafe { DwmGetCompositionTimingInfo(null_mut(), &mut info) };
    info
}

fn refresh_us(info: &DWM_TIMING_INFO) -> u64 {
    let rate = info.rateRefresh;
    if rate.uiNumerator == 0 {
        16_667
    } else {
        1_000_000 * u64::from(rate.uiDenominator) / u64::from(rate.uiNumerator)
    }
}

fn timing_line() -> String {
    let info = timing();
    let i = info;
    format!(
        "timing refresh_us={} cRefresh={} cFrame={} cFramesLate={} cFramesDropped={} cFramesMissed={} cFramesDisplayed={} cFramesComplete={} cFramesPending={} cFramesAvailable={} cRefreshesDisplayed={} cRefreshesPresented={} cFrameSubmitted={} cFrameConfirmed={} cFramesOutstanding={} cPixelsReceived={} cPixelsDrawn={} cBuffersEmpty={}",
        refresh_us(&info),
        { i.cRefresh },
        { i.cFrame },
        { i.cFramesLate },
        { i.cFramesDropped },
        { i.cFramesMissed },
        { i.cFramesDisplayed },
        { i.cFramesComplete },
        { i.cFramesPending },
        { i.cFramesAvailable },
        { i.cRefreshesDisplayed },
        { i.cRefreshesPresented },
        { i.cFrameSubmitted },
        { i.cFrameConfirmed },
        { i.cFramesOutstanding },
        { i.cPixelsReceived },
        { i.cPixelsDrawn },
        { i.cBuffersEmpty },
    )
}

fn timing_delta(a: &DWM_TIMING_INFO, b: &DWM_TIMING_INFO) -> String {
    format!(
        "dwm refreshes={} frames={} late={} dropped={} missed={} displayed={}",
        { b.cRefresh }.wrapping_sub({ a.cRefresh }),
        { b.cFrame }.wrapping_sub({ a.cFrame }),
        { b.cFramesLate }.wrapping_sub({ a.cFramesLate }),
        { b.cFramesDropped }.wrapping_sub({ a.cFramesDropped }),
        { b.cFramesMissed }.wrapping_sub({ a.cFramesMissed }),
        { b.cFramesDisplayed }.wrapping_sub({ a.cFramesDisplayed }),
    )
}

// The host: a window of the probe's own, on a thread of its own that does nothing but pump its
// messages, so that it never holds up a broadcast. Requests reach it as thread messages.
struct Host {
    thread: u32,
    replies: Receiver<String>,
    window: Mutex<Option<(usize, POINT)>>,
}

enum Request {
    Create(String, RECT),
    Show(bool),
    Destroy,
}

static REQUESTS: OnceLock<Mutex<Vec<Request>>> = OnceLock::new();
static CREATED: OnceLock<Mutex<Option<usize>>> = OnceLock::new();

impl Host {
    fn start() -> Host {
        let (ready, replies) = mpsc::channel();
        let (thread_id, thread_known) = mpsc::channel();
        thread::spawn(move || pump(thread_id, ready));
        let thread = thread_known.recv().unwrap();
        Host { thread, replies, window: Mutex::new(None) }
    }

    fn ask(&self, request: Request) -> String {
        REQUESTS.get_or_init(|| Mutex::new(Vec::new())).lock().unwrap().push(request);
        unsafe { PostThreadMessageW(self.thread, WM_APP, 0, 0) };
        self.replies.recv().unwrap_or_default()
    }

    fn create(&self, variant: &str, rect: RECT) -> String {
        let answer = self.ask(Request::Create(variant.to_owned(), rect));
        let created = *CREATED.get_or_init(|| Mutex::new(None)).lock().unwrap();
        *self.window.lock().unwrap() = created.map(|window| (window, POINT { x: rect.left, y: rect.top }));
        answer
    }

    fn show(&self, on: bool) -> String {
        self.ask(Request::Show(on))
    }

    fn destroy(&self) -> String {
        let answer = self.ask(Request::Destroy);
        *self.window.lock().unwrap() = None;
        answer
    }

    fn window(&self) -> Option<HWND> {
        self.window.lock().unwrap().map(|(window, _)| window as HWND)
    }

    fn origin(&self) -> POINT {
        self.window.lock().unwrap().map_or(POINT { x: 0, y: 0 }, |(_, origin)| origin)
    }
}

fn pump(thread_id: Sender<u32>, replies: Sender<String>) {
    let mut message = MSG::default();
    unsafe { PeekMessageW(&mut message, null_mut(), 0, 0, PM_NOREMOVE) };
    thread_id.send(unsafe { GetCurrentThreadId() }).unwrap();
    let class = register_class();
    let mut window: HWND = null_mut();
    while unsafe { GetMessageW(&mut message, null_mut(), 0, 0) } > 0 {
        if message.hwnd.is_null() && message.message == WM_APP {
            let requests: Vec<Request> =
                REQUESTS.get_or_init(|| Mutex::new(Vec::new())).lock().unwrap().drain(..).collect();
            for request in requests {
                let answer = match request {
                    Request::Create(variant, rect) => {
                        if !window.is_null() {
                            unsafe { DestroyWindow(window) };
                        }
                        let started = Instant::now();
                        window = create_host(class, &variant, rect);
                        *CREATED.get_or_init(|| Mutex::new(None)).lock().unwrap() =
                            (!window.is_null()).then_some(window as usize);
                        let error = if window.is_null() { unsafe { GetLastError() } } else { 0 };
                        format!(
                            "host {variant} hwnd={:x} error={error} took_us={}",
                            window as usize,
                            started.elapsed().as_micros()
                        )
                    }
                    Request::Show(on) => {
                        let started = Instant::now();
                        unsafe { ShowWindow(window, if on { SW_SHOWNOACTIVATE } else { SW_HIDE }) };
                        if on {
                            let flags = SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOMOVE;
                            unsafe { SetWindowPos(window, HWND_TOPMOST, 0, 0, 0, 0, flags) };
                        }
                        format!("hostshow {on} took_us={}", started.elapsed().as_micros())
                    }
                    Request::Destroy => {
                        if !window.is_null() {
                            unsafe { DestroyWindow(window) };
                        }
                        window = null_mut();
                        *CREATED.get_or_init(|| Mutex::new(None)).lock().unwrap() = None;
                        "hostfree".to_owned()
                    }
                };
                let _ = replies.send(answer);
            }
            continue;
        }
        unsafe {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

fn register_class() -> *const u16 {
    static NAME: OnceLock<Vec<u16>> = OnceLock::new();
    let name = NAME.get_or_init(|| wide("kw-dwm-probe-host"));
    let class = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(host_procedure),
        hInstance: unsafe { GetModuleHandleW(null()) },
        hbrBackground: unsafe { CreateSolidBrush(KEY) },
        lpszClassName: name.as_ptr(),
        ..Default::default()
    };
    unsafe { RegisterClassExW(&class) };
    name.as_ptr()
}

fn create_host(class: *const u16, variant: &str, rect: RECT) -> HWND {
    let base = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TRANSPARENT;
    let extended = match variant {
        "key" => base | WS_EX_LAYERED,
        "noredir" => base | WS_EX_NOREDIRECTIONBITMAP,
        "noredir-layered" => base | WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED,
        "alpha" => base | WS_EX_LAYERED,
        _ => base,
    };
    let title = wide("");
    let window = unsafe {
        CreateWindowExW(
            extended,
            class,
            title.as_ptr(),
            WS_POPUP,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        )
    };
    if !window.is_null() {
        match variant {
            "key" => unsafe { SetLayeredWindowAttributes(window, KEY, 0, LWA_COLORKEY) },
            "noredir-layered" | "alpha" => unsafe { SetLayeredWindowAttributes(window, 0, 255, LWA_ALPHA) },
            _ => 1,
        };
    }
    window
}

unsafe extern "system" fn host_procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_NCHITTEST => HTTRANSPARENT as LRESULT,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}
