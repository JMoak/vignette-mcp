use std::ptr::{null, null_mut};
use std::sync::mpsc;
use std::thread;

use windows_sys::Win32::Foundation::{
    CloseHandle, FILETIME, HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows_sys::Win32::Graphics::Dwm::{
    DWM_THUMBNAIL_PROPERTIES, DWM_TIMING_INFO, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_RECTSOURCE,
    DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE, DWMWA_BORDER_COLOR, DWMWA_COLOR_DEFAULT, DWMWA_COLOR_NONE,
    DwmFlush, DwmGetCompositionTimingInfo, DwmRegisterThumbnail, DwmSetWindowAttribute,
    DwmUnregisterThumbnail, DwmUpdateThumbnailProperties,
};
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetProcessTimes, INFINITE, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, WaitForSingleObject,
};
use windows_sys::Win32::UI::HiDpi::{
    AreDpiAwarenessContextsEqual, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow,
    GetThreadDpiAwarenessContext, SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BeginDeferWindowPos, CreateWindowExW, DefWindowProcW, DeferWindowPos, DispatchMessageW,
    EndDeferWindowPos, GA_ROOT, GUI_INMOVESIZE, GUITHREADINFO, GW_HWNDNEXT, GW_HWNDPREV, GW_OWNER,
    GWL_EXSTYLE, GetAncestor, GetClientRect, GetGUIThreadInfo, GetLayeredWindowAttributes, GetMessageW,
    GetSystemMetrics, GetTopWindow, GetWindow, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId,
    HTTRANSPARENT, HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST, IsWindowVisible, LWA_ALPHA, MA_NOACTIVATE, MSG,
    RegisterClassExW, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_HIDE,
    SW_SHOWNOACTIVATE, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE,
    SWP_NOZORDER, SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage,
    WM_MOUSEACTIVATE, WM_NCHITTEST, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::protocol::{Paint, Rgb};
use crate::screen::{Point, Rect, Size, Window};

pub const POSITION_ONLY: u32 = SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOACTIVATE;
/// A change of the order alone: never a place, a size, the focus or an owner.
pub const ORDER_ONLY: u32 = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;

const LONGEST_WALK_UP: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum After {
    Top,
    Window(Window),
}

/// What one call may change about a window: where it is, how large it is, what it stands under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    pub window: Window,
    pub to: Option<Point>,
    pub size: Option<Size>,
    pub after: Option<After>,
}

// Every call starts from a move that touches nothing else and gives up only what it was asked to
// change. None of them can show, hide, activate or reframe a window.
pub fn flags_of(placement: &Placement) -> u32 {
    let mut flags = POSITION_ONLY;
    if placement.to.is_none() {
        flags |= SWP_NOMOVE;
    }
    if placement.size.is_some() {
        flags &= !SWP_NOSIZE;
    }
    if placement.after.is_some() {
        flags &= !SWP_NOZORDER;
    }
    flags
}

pub struct Parent {
    pub pid: u32,
    process: usize,
}

impl Parent {
    pub fn discover() -> Option<Parent> {
        let pid = parent_pid_of(std::process::id())?;
        let process = open_to_watch(pid)?;
        let older = started_at(process)? <= started_at(unsafe { GetCurrentProcess() })?;
        older.then_some(Parent { pid, process: process as usize })
    }

    pub fn wait_until_gone(&self) {
        unsafe { WaitForSingleObject(self.process as HANDLE, INFINITE) };
    }
}

pub fn enable_per_monitor_dpi() -> bool {
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let current = unsafe { GetThreadDpiAwarenessContext() };
    unsafe { AreDpiAwarenessContextsEqual(current, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) != 0 }
}

pub fn owner_pid(window: Window) -> Option<u32> {
    let mut pid = 0;
    let thread = unsafe { GetWindowThreadProcessId(handle(window), &mut pid) };
    (thread != 0).then_some(pid)
}

pub fn is_top_level(window: Window) -> bool {
    unsafe { GetAncestor(handle(window), GA_ROOT) == handle(window) }
}

/// Whether another window owns this one (as the app's console owns its panes).
pub fn is_owned(window: Window) -> bool {
    !unsafe { GetWindow(handle(window), GW_OWNER) }.is_null()
}

pub fn is_visible(window: Window) -> bool {
    unsafe { IsWindowVisible(handle(window)) != 0 }
}

/// Whether the keeper is moving or sizing this window by hand right now.
pub fn in_the_keepers_hand(window: Window) -> bool {
    let thread = unsafe { GetWindowThreadProcessId(handle(window), null_mut()) };
    let mut gui = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    let known = thread != 0 && unsafe { GetGUIThreadInfo(thread, &mut gui) } != 0;
    known && gui.flags & GUI_INMOVESIZE != 0 && gui.hwndMoveSize == handle(window)
}

/// These windows in the order they stand, the lowest first; any not standing are left out.
pub fn lowest_first(windows: &[Window]) -> Vec<Window> {
    let mut found = Vec::with_capacity(windows.len());
    let mut walking = unsafe { GetTopWindow(null_mut()) };
    for _ in 0..LONGEST_WALK_UP * 4 {
        if walking.is_null() || found.len() == windows.len() {
            break;
        }
        if windows.contains(&Window(walking as usize)) {
            found.push(Window(walking as usize));
        }
        walking = unsafe { GetWindow(walking, GW_HWNDNEXT) };
    }
    found.reverse();
    found
}

pub fn corner(window: Window) -> Option<Point> {
    frame(window).map(|frame| frame.origin)
}

pub fn frame(window: Window) -> Option<Rect> {
    let mut frame = RECT::default();
    let found = unsafe { GetWindowRect(handle(window), &mut frame) } != 0;
    found.then_some(Rect {
        origin: Point { x: frame.left, y: frame.top },
        size: Size { width: frame.right - frame.left, height: frame.bottom - frame.top },
    })
}

/// Whether a window stands among the windows kept always on top: it is, or a window that owns it
/// is (owned windows stand above their owner, in its band).
pub fn is_topmost(window: Window) -> bool {
    let mut walking = handle(window);
    for _ in 0..8 {
        if walking.is_null() {
            return false;
        }
        let style = unsafe { GetWindowLongPtrW(walking, GWL_EXSTYLE) };
        if style & WS_EX_TOPMOST as isize != 0 {
            return true;
        }
        walking = unsafe { GetWindow(walking, GW_OWNER) };
    }
    false
}

/// Puts a window at the top of the windows kept always on top (its owned windows go with it, as
/// Windows keeps them above it), without activating it or moving its owner.
pub fn to_top_band(window: Window) {
    unsafe { SetWindowPos(handle(window), HWND_TOPMOST, 0, 0, 0, 0, ORDER_ONLY) };
}

/// Puts a window at the top of the ordinary windows, under every window kept on top (out of that
/// band if it stands in it, else to the top of its own), then directly under `under` if given;
/// without activating it or moving its owner.
pub fn to_ordinary_band(window: Window, under: Option<Window>) {
    let style = unsafe { GetWindowLongPtrW(handle(window), GWL_EXSTYLE) };
    let band = if style & WS_EX_TOPMOST as isize != 0 { HWND_NOTOPMOST } else { HWND_TOP };
    unsafe { SetWindowPos(handle(window), band, 0, 0, 0, 0, ORDER_ONLY) };
    if let Some(under) = under {
        unsafe { SetWindowPos(handle(window), handle(under), 0, 0, 0, 0, ORDER_ONLY) };
    }
}

pub fn nearest_above(base: Window, skipping: &[Window]) -> Option<Window> {
    let mut above = unsafe { GetWindow(handle(base), GW_HWNDPREV) };
    for _ in 0..LONGEST_WALK_UP {
        if above.is_null() {
            return None;
        }
        let window = Window(above as usize);
        if !skipping.contains(&window) {
            return Some(window);
        }
        above = unsafe { GetWindow(above, GW_HWNDPREV) };
    }
    None
}

pub fn place_each_async(placements: &[Placement]) {
    for placement in placements {
        let Asked { after, x, y, width, height, flags } = asked(placement);
        let window = handle(placement.window);
        unsafe { SetWindowPos(window, after, x, y, width, height, flags | SWP_ASYNCWINDOWPOS) };
    }
}

// One call after another, each finished before the next: the only way an order that names
// earlier windows of the same list comes out right when a batch cannot be used.
pub fn place_each_in_turn(placements: &[Placement]) {
    for placement in placements {
        let Asked { after, x, y, width, height, flags } = asked(placement);
        unsafe { SetWindowPos(handle(placement.window), after, x, y, width, height, flags) };
    }
}

pub fn place_as_one_batch(placements: &[Placement]) -> bool {
    let mut batch = unsafe { BeginDeferWindowPos(placements.len() as i32) };
    for placement in placements {
        if batch.is_null() {
            return false;
        }
        let Asked { after, x, y, width, height, flags } = asked(placement);
        batch = unsafe { DeferWindowPos(batch, handle(placement.window), after, x, y, width, height, flags) };
    }
    !batch.is_null() && unsafe { EndDeferWindowPos(batch) } != 0
}

struct Asked {
    after: HWND,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    flags: u32,
}

fn asked(placement: &Placement) -> Asked {
    let Point { x, y } = placement.to.unwrap_or(Point { x: 0, y: 0 });
    let Size { width, height } = placement.size.unwrap_or(Size { width: 0, height: 0 });
    let after = match placement.after {
        Some(After::Window(window)) => handle(window),
        Some(After::Top) | None => HWND_TOP,
    };
    Asked { after, x, y, width, height, flags: flags_of(placement) }
}

pub fn set_border(window: Window, paint: Paint) -> Result<(), i32> {
    let colour = match paint {
        Paint::Colour(colour) => colorref(colour),
        Paint::System => DWMWA_COLOR_DEFAULT,
        Paint::Nothing => DWMWA_COLOR_NONE,
    };
    let size = size_of_val(&colour) as u32;
    let result = unsafe {
        DwmSetWindowAttribute(handle(window), DWMWA_BORDER_COLOR as u32, (&raw const colour).cast(), size)
    };
    if result < 0 { Err(result) } else { Ok(()) }
}

pub fn wait_for_composition() -> bool {
    unsafe { DwmFlush() >= 0 }
}

pub fn refresh_period_us() -> Option<u64> {
    let mut timing = DWM_TIMING_INFO { cbSize: size_of::<DWM_TIMING_INFO>() as u32, ..Default::default() };
    let known = unsafe { DwmGetCompositionTimingInfo(null_mut(), &mut timing) } >= 0;
    let rate = timing.rateRefresh;
    (known && rate.uiNumerator > 0)
        .then(|| 1_000_000 * u64::from(rate.uiDenominator) / u64::from(rate.uiNumerator))
}

/// The window's opacity, 0 to 255. Electron makes a pane layered when it is created at opacity 0,
/// and sets it with this same call; a window that is not layered is made so first.
pub fn set_opacity(window: Window, alpha: u8) -> bool {
    let style = unsafe { GetWindowLongPtrW(handle(window), GWL_EXSTYLE) };
    if style & WS_EX_LAYERED as isize == 0 {
        unsafe { SetWindowLongPtrW(handle(window), GWL_EXSTYLE, style | WS_EX_LAYERED as isize) };
    }
    unsafe { SetLayeredWindowAttributes(handle(window), 0, alpha, LWA_ALPHA) != 0 }
}

pub fn opacity(window: Window) -> u8 {
    let style = unsafe { GetWindowLongPtrW(handle(window), GWL_EXSTYLE) };
    if style & WS_EX_LAYERED as isize == 0 {
        return 255;
    }
    let (mut key, mut alpha, mut flags) = (0u32, 0u8, 0u32);
    let known = unsafe { GetLayeredWindowAttributes(handle(window), &mut key, &mut alpha, &mut flags) } != 0;
    if known && flags & LWA_ALPHA != 0 { alpha } else { 255 }
}

pub fn client_on_screen(window: Window) -> Option<Rect> {
    let mut client = RECT::default();
    let mut corner = POINT { x: 0, y: 0 };
    let known = unsafe { GetClientRect(handle(window), &mut client) } != 0
        && unsafe { ClientToScreen(handle(window), &mut corner) } != 0;
    known.then_some(Rect {
        origin: Point { x: corner.x, y: corner.y },
        size: Size { width: client.right, height: client.bottom },
    })
}

/// The display scale of the window's monitor: 2 at 200%.
pub fn scale_of(window: Window) -> f64 {
    match unsafe { GetDpiForWindow(handle(window)) } {
        0 => 1.0,
        dpi => f64::from(dpi) / 96.0,
    }
}

/// The performance counter in microseconds: the clock Windows.Graphics.Capture stamps frames with.
pub fn counter_us() -> u64 {
    let (mut count, mut frequency) = (0i64, 0i64);
    unsafe { QueryPerformanceCounter(&mut count) };
    unsafe { QueryPerformanceFrequency(&mut frequency) };
    if frequency <= 0 {
        return 0;
    }
    u64::try_from(i128::from(count) * 1_000_000 / i128::from(frequency)).unwrap_or(0)
}

/// The compositor's own count of frames, where Windows keeps it (it did not on build 26300).
pub fn composed_frames() -> Option<u64> {
    let mut timing = DWM_TIMING_INFO { cbSize: size_of::<DWM_TIMING_INFO>() as u32, ..Default::default() };
    let known = unsafe { DwmGetCompositionTimingInfo(null_mut(), &mut timing) } >= 0;
    known.then_some(timing.cFrame)
}

/// The mover's own window, where pictures of its parent's windows are drawn. It has no surface of
/// its own (nothing to paint), lets the pointer through, never activates and is not in the
/// taskbar. It lives on a thread that does nothing but pump its messages, so a broadcast never
/// waits on it, and it is hidden whenever no picture is up.
pub struct Host {
    window: usize,
    origin: Point,
}

/// A live picture of a window, drawn by the compositor in the host.
pub struct Picture(isize);

impl Host {
    pub fn make() -> Option<Host> {
        let (made, handle_sent) = mpsc::channel();
        thread::Builder::new().name("host".to_owned()).spawn(move || pump_host(&made)).ok()?;
        let window = handle_sent.recv().ok()??;
        Some(Host { window, origin: Point { x: 0, y: 0 } })
    }

    pub fn window(&self) -> Window {
        Window(self.window)
    }

    /// Covers every display, and stands directly above `above` (or at the top), without activating;
    /// the windows `skipping` names (the mover's other hosts) do not count as standing above it.
    pub fn show_above(&mut self, above: Option<Window>, skipping: &[Window]) {
        let host = self.window as HWND;
        let x = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
        let y = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
        let width = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) };
        let height = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) };
        self.origin = Point { x, y };
        let mut ours = skipping.to_vec();
        ours.push(Window(self.window));
        // A window kept always on top stands among the topmost windows, where a host that is not
        // topmost cannot follow it: the host takes the band of the windows it pictures first.
        let band = if above.is_some_and(is_topmost) { HWND_TOPMOST } else { HWND_NOTOPMOST };
        if is_topmost(Window(self.window)) != (band == HWND_TOPMOST) {
            unsafe {
                SetWindowPos(
                    host,
                    band,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                )
            };
        }
        let after = above.and_then(|window| nearest_above(window, &ours));
        let after = after.map_or(HWND_TOP, handle);
        unsafe { SetWindowPos(host, after, x, y, width, height, SWP_NOACTIVATE | SWP_NOOWNERZORDER) };
        unsafe { ShowWindow(host, SW_SHOWNOACTIVATE) };
    }

    pub fn hide(&self) {
        unsafe { ShowWindow(self.window as HWND, SW_HIDE) };
    }

    /// Leaves the windows kept always on top, staying hidden or shown as it is.
    pub fn leave_top_band(&self) {
        if is_topmost(Window(self.window)) {
            unsafe { SetWindowPos(self.window as HWND, HWND_NOTOPMOST, 0, 0, 0, 0, ORDER_ONLY) };
        }
    }

    /// Stands directly under another window, in its band.
    pub fn put_under(&self, above: Window) {
        let host = self.window as HWND;
        let band = if is_topmost(above) { HWND_TOPMOST } else { HWND_NOTOPMOST };
        if is_topmost(Window(self.window)) != (band == HWND_TOPMOST) {
            unsafe {
                SetWindowPos(
                    host,
                    band,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                )
            };
        }
        unsafe {
            SetWindowPos(
                host,
                handle(above),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            )
        };
    }

    pub fn picture_of(&self, source: Window) -> Result<Picture, i32> {
        let mut id = 0isize;
        let result = unsafe { DwmRegisterThumbnail(self.window as HWND, handle(source), &mut id) };
        if result < 0 { Err(result) } else { Ok(Picture(id)) }
    }

    /// Draws the source's client area (or, with `client_only` false, the whole window), or only
    /// the part `source` names (in the client area's, or the window's, own pixels), into `rect`
    /// (screen pixels) at `opacity`. Opacity 0 hides it.
    pub fn draw(
        &self,
        picture: &Picture,
        rect: Rect,
        source: Option<Rect>,
        client_only: bool,
        opacity: u8,
    ) -> bool {
        let Rect { origin, size } = rect;
        let destination = RECT {
            left: origin.x - self.origin.x,
            top: origin.y - self.origin.y,
            right: origin.x - self.origin.x + size.width,
            bottom: origin.y - self.origin.y + size.height,
        };
        let (cropped, source) = match source {
            Some(Rect { origin, size }) => (
                DWM_TNP_RECTSOURCE,
                RECT {
                    left: origin.x,
                    top: origin.y,
                    right: origin.x + size.width,
                    bottom: origin.y + size.height,
                },
            ),
            None => (0, RECT::default()),
        };
        let properties = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION
                | DWM_TNP_OPACITY
                | DWM_TNP_VISIBLE
                | DWM_TNP_SOURCECLIENTAREAONLY
                | cropped,
            rcDestination: destination,
            rcSource: source,
            opacity,
            fVisible: i32::from(opacity > 0 && size.width > 0 && size.height > 0),
            fSourceClientAreaOnly: i32::from(client_only),
        };
        unsafe { DwmUpdateThumbnailProperties(picture.0, &properties) >= 0 }
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        unsafe { DwmUnregisterThumbnail(self.0) };
    }
}

/// The highest of these windows in the order windows stand, or none of them standing.
pub fn highest_of(windows: &[Window]) -> Option<Window> {
    let mut walking = unsafe { GetTopWindow(null_mut()) };
    for _ in 0..LONGEST_WALK_UP * 4 {
        if walking.is_null() {
            return None;
        }
        let window = Window(walking as usize);
        if windows.contains(&window) {
            return Some(window);
        }
        walking = unsafe { GetWindow(walking, GW_HWNDNEXT) };
    }
    None
}

fn pump_host(made: &mpsc::Sender<Option<usize>>) {
    let window = make_host_window();
    let _ = made.send((!window.is_null()).then_some(window as usize));
    if window.is_null() {
        return;
    }
    let mut message = MSG::default();
    while unsafe { GetMessageW(&mut message, null_mut(), 0, 0) } > 0 {
        unsafe {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

fn make_host_window() -> HWND {
    let name: Vec<u16> = "kw-panes-mover-host".encode_utf16().chain(Some(0)).collect();
    let module = unsafe { GetModuleHandleW(null()) };
    let class = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(host_procedure),
        hInstance: module,
        lpszClassName: name.as_ptr(),
        ..Default::default()
    };
    unsafe { RegisterClassExW(&class) };
    let extended =
        WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    let window = unsafe {
        CreateWindowExW(
            extended,
            name.as_ptr(),
            name.as_ptr(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            null_mut(),
            null_mut(),
            module,
            null(),
        )
    };
    if !window.is_null() {
        unsafe { SetLayeredWindowAttributes(window, 0, 255, LWA_ALPHA) };
    }
    window
}

// The pointer goes through, and a click never activates it.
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

fn handle(window: Window) -> HWND {
    window.0 as HWND
}

fn colorref(colour: Rgb) -> u32 {
    u32::from(colour.red) | u32::from(colour.green) << 8 | u32::from(colour.blue) << 16
}

fn ticks(time: FILETIME) -> u64 {
    u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime)
}

fn parent_pid_of(pid: u32) -> Option<u32> {
    let processes = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if processes == INVALID_HANDLE_VALUE {
        return None;
    }
    let parent = find_process(processes, pid).map(|entry| entry.th32ParentProcessID);
    unsafe { CloseHandle(processes) };
    parent
}

fn find_process(processes: HANDLE, pid: u32) -> Option<PROCESSENTRY32W> {
    let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    let mut more = unsafe { Process32FirstW(processes, &mut entry) } != 0;
    while more && entry.th32ProcessID != pid {
        more = unsafe { Process32NextW(processes, &mut entry) } != 0;
    }
    more.then_some(entry)
}

fn open_to_watch(pid: u32) -> Option<HANDLE> {
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, 0, pid) };
    (!process.is_null()).then_some(process)
}

fn started_at(process: HANDLE) -> Option<u64> {
    let (mut created, mut exited, mut kernel, mut user) = Default::default();
    let known = unsafe { GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user) } != 0;
    known.then(|| ticks(created))
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SWP_FRAMECHANGED, SWP_HIDEWINDOW, SWP_SHOWWINDOW};

    use super::*;

    fn every_placement() -> Vec<Placement> {
        let window = Window(1);
        let to = Some(Point { x: 1, y: 2 });
        let size = Some(Size { width: 3, height: 4 });
        let orders = [None, Some(After::Top), Some(After::Window(Window(2)))];
        let mut placements = Vec::new();
        for to in [None, to] {
            for size in [None, size] {
                for after in orders {
                    placements.push(Placement { window, to, size, after });
                }
            }
        }
        placements
    }

    #[test]
    fn a_placement_gives_up_only_what_it_was_asked_to_change() {
        let window = Window(1);
        let to = Some(Point { x: 1, y: 2 });
        let size = Some(Size { width: 3, height: 4 });
        let flags = |to, size, after| flags_of(&Placement { window, to, size, after });
        assert_eq!(flags(to, None, None), POSITION_ONLY);
        assert_eq!(flags(to, size, None), POSITION_ONLY & !SWP_NOSIZE);
        assert_eq!(flags(None, None, Some(After::Top)), (POSITION_ONLY | SWP_NOMOVE) & !SWP_NOZORDER);
        assert_eq!(flags(to, size, Some(After::Top)), SWP_NOOWNERZORDER | SWP_NOACTIVATE);
    }

    #[test]
    fn no_placement_activates_shows_hides_reframes_or_moves_an_owner() {
        let never = SWP_SHOWWINDOW | SWP_HIDEWINDOW | SWP_FRAMECHANGED;
        let always = SWP_NOACTIVATE | SWP_NOOWNERZORDER;
        for placement in every_placement() {
            let flags = flags_of(&placement) | SWP_ASYNCWINDOWPOS;
            assert_eq!(flags & never, 0, "{placement:?}");
            assert_eq!(flags & always, always, "{placement:?}");
        }
    }

    #[test]
    fn a_change_of_band_never_moves_sizes_shows_hides_activates_or_moves_an_owner() {
        let keeps = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
        assert_eq!(ORDER_ONLY & keeps, keeps);
        assert_eq!(ORDER_ONLY & (SWP_SHOWWINDOW | SWP_HIDEWINDOW | SWP_FRAMECHANGED | SWP_NOZORDER), 0);
    }

    #[test]
    fn a_move_never_sizes_reorders_or_activates() {
        let keeps = SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOACTIVATE;
        assert_eq!(POSITION_ONLY & keeps, keeps);
    }

    #[test]
    fn a_move_never_shows_hides_or_reframes() {
        let forbidden = SWP_SHOWWINDOW | SWP_HIDEWINDOW | SWP_FRAMECHANGED | SWP_NOMOVE;
        assert_eq!((POSITION_ONLY | SWP_ASYNCWINDOWPOS) & forbidden, 0);
    }

    #[test]
    fn packs_a_colour_the_way_the_compositor_reads_it() {
        assert_eq!(colorref(Rgb { red: 0xff, green: 0x88, blue: 0x00 }), 0x0000_88ff);
        assert_eq!(colorref(Rgb { red: 0x12, green: 0x34, blue: 0x56 }), 0x0056_3412);
    }

    #[test]
    fn finds_the_process_that_started_this_one() {
        let parent = Parent::discover().expect("a test run has a parent");
        assert_ne!(parent.pid, std::process::id());
        assert_ne!(parent.pid, 0);
    }

    #[test]
    fn finds_no_owner_for_a_handle_that_is_not_a_window() {
        assert_eq!(owner_pid(Window(1)), None);
        assert_eq!(corner(Window(1)), None);
    }
}
