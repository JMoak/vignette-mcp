use crate::bounds::Bounds;
use crate::pointer::{Feedback, Pointer};
use crate::scene::{
    CLOSE, Draw, H as LOGICAL_HEIGHT, MAX_SPRITES, Regions, Sprite, W as LOGICAL_WIDTH, intersects,
};
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::time::Duration;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WAIT_FAILED, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, BitBlt, COMPLEXREGION,
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DC_BRUSH, DEFAULT_CHARSET, DIB_RGB_COLORS,
    DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, EndPaint,
    FillRect, GdiFlush, GetStockObject, HBITMAP, HDC, HGDIOBJ, IntersectClipRect, InvalidateRect,
    PAINTSTRUCT, SIMPLEREGION, SRCCOPY, SelectClipRgn, SelectObject, SetBkMode, SetDCBrushColor,
    SetTextColor, TRANSPARENT, UpdateWindow,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent};
use windows_sys::Win32::UI::Controls::WM_MOUSELEAVE;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetClientRect,
    GetForegroundWindow, GetLayeredWindowAttributes, GetWindowLongPtrW, GetWindowRect, IDC_ARROW, IDC_HAND,
    IsWindow, LWA_ALPHA, LoadCursorW, MA_NOACTIVATE, MSG, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx,
    PM_REMOVE, PeekMessageW, QS_ALLINPUT, RegisterClassW, SW_SHOWNOACTIVATE, SendMessageW, SetCursor,
    SetLayeredWindowAttributes, SetWindowLongPtrW, ShowWindow, WM_CANCELMODE, WM_CAPTURECHANGED, WM_CLOSE,
    WM_ERASEBKGND, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT,
    WM_PRINTCLIENT, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows_sys::core::w;

pub const SCALE: i32 = 2;
pub const W: i32 = LOGICAL_WIDTH * SCALE;
pub const H: i32 = LOGICAL_HEIGHT * SCALE;

fn check(success: bool) -> io::Result<()> {
    if success { Ok(()) } else { Err(io::Error::last_os_error()) }
}

#[derive(Clone)]
pub struct Wake(Arc<OwnedHandle>);

impl Wake {
    pub fn new() -> io::Result<Self> {
        let event = unsafe { CreateEventW(null(), 0, 0, null()) };
        check(!event.is_null())?;
        Ok(Self(Arc::new(unsafe { OwnedHandle::from_raw_handle(event) })))
    }
    pub fn notify(&self) {
        unsafe {
            SetEvent(self.0.as_raw_handle());
        }
    }
    pub fn wait(&self, timeout: Option<Duration>) -> io::Result<()> {
        let handle = self.0.as_raw_handle();
        let ms = timeout.map_or(INFINITE, |t| t.as_millis().clamp(1, u32::MAX as u128 - 1) as u32);
        let result = unsafe { MsgWaitForMultipleObjectsEx(1, &handle, ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
        check(result != WAIT_FAILED)
    }
}

pub fn dispatch() {
    pump(|_| {});
}

fn pump(mut queued: impl FnMut(&MSG)) {
    let mut message = MSG::default();
    while unsafe { PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) } != 0 {
        queued(&message);
        unsafe {
            DispatchMessageW(&message);
        }
    }
}

const WHOLE: [i32; 4] = [0, 0, LOGICAL_WIDTH, LOGICAL_HEIGHT];

#[derive(PartialEq)]
struct Stamp {
    rect: [i32; 4],
    rgb: u32,
    label: Option<(i32, i32, Box<str>)>,
}

impl Stamp {
    fn record(commands: &[Draw<'_>]) -> Vec<Self> {
        commands
            .iter()
            .map(|draw| Self {
                rect: draw.rect,
                rgb: draw.rgb,
                label: draw.label.map(|(size, weight, text)| (size, weight, text.into())),
            })
            .collect()
    }
}

// Compare paint, never hit regions. A changed command can expose the pixels
// under its old rectangle as well as cover the pixels in its new rectangle.
fn damage(before: &[Stamp], after: &[Stamp]) -> Option<[i32; 4]> {
    let prefix = before.iter().zip(after).take_while(|(a, b)| a == b).count();
    let (a, b) = (&before[prefix..], &after[prefix..]);
    let suffix = a.iter().rev().zip(b.iter().rev()).take_while(|(a, b)| a == b).count();
    a[..a.len() - suffix].iter().chain(&b[..b.len() - suffix]).map(|stamp| stamp.rect).reduce(union)
}

fn union([x, y, r, b]: [i32; 4], [x2, y2, r2, b2]: [i32; 4]) -> [i32; 4] {
    [x.min(x2), y.min(y2), r.max(r2), b.max(b2)]
}

#[derive(Default)]
struct Changes {
    dirty: [Option<[i32; 4]>; MAX_SPRITES + 1],
    delay: Option<Duration>,
}

pub struct Frame {
    sprites: Vec<Sprite>,
    shown: [Option<usize>; MAX_SPRITES],
    stamps: Vec<Stamp>,
    feedback: Option<Feedback>,
    underlay: Vec<u8>,
    bounds: Bounds,
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut u8,
}

impl Frame {
    fn blank(bounds: Bounds) -> io::Result<Self> {
        let [width, height] = bounds.size();
        let mut frame = Self {
            sprites: Vec::new(),
            shown: [None; MAX_SPRITES],
            stamps: Vec::new(),
            feedback: None,
            underlay: Vec::new(),
            bounds,
            dc: null_mut(),
            bitmap: null_mut(),
            previous: null_mut(),
            bits: null_mut(),
        };
        frame.dc = unsafe { CreateCompatibleDC(null_mut()) };
        check(!frame.dc.is_null())?;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = null_mut();
        frame.bitmap = unsafe { CreateDIBSection(frame.dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0) };
        check(!frame.bitmap.is_null() && !bits.is_null())?;
        frame.bits = bits.cast();
        frame.previous = unsafe { SelectObject(frame.dc, frame.bitmap) };
        check(!frame.previous.is_null())?;
        Ok(frame)
    }

    pub fn draw(commands: &[Draw]) -> io::Result<Self> {
        Self::draw_at(commands, Bounds::DEFAULT)
    }

    pub fn draw_at(commands: &[Draw], bounds: Bounds) -> io::Result<Self> {
        let mut frame = Self::blank(bounds)?;
        frame.stamps = Stamp::record(commands);
        frame.paint(commands, WHOLE)?;
        Ok(frame)
    }

    pub fn with_sprites(mut self, sprites: Vec<Sprite>, elapsed_ms: Option<u64>) -> io::Result<Self> {
        if sprites.len() > MAX_SPRITES || !self.sprites.is_empty() {
            return Err(io::Error::other("invalid sprite layer"));
        }
        self.sprites = sprites;
        self.animate(elapsed_ms)?;
        Ok(self)
    }

    fn animate(&mut self, elapsed_ms: Option<u64>) -> io::Result<Changes> {
        let mut changes = Changes::default();
        for (i, sprite) in self.sprites.iter().enumerate() {
            let (next, delay) = sprite.sample(elapsed_ms);
            if let Some(ms) = delay {
                let wait = Duration::from_millis(ms);
                changes.delay = Some(changes.delay.map_or(wait, |last| last.min(wait)));
            }
            if self.shown[i] != Some(next) {
                changes.dirty[i] = Some(sprite.rect);
                self.shown[i] = Some(next);
            }
        }
        if changes.dirty.iter().all(Option::is_none) {
            return Ok(changes);
        }
        let covered =
            self.feedback.filter(|f| changes.dirty.iter().flatten().any(|&r| intersects(f.rect, r)));
        if covered.is_some() {
            self.feedback(None)?;
        }
        check(unsafe { GdiFlush() } != 0)?;
        let bounds = self.bounds;
        let [width, height] = bounds.size().map(|v| v as usize);
        // The DIB is 32-bit aligned. Cell edges use the same scale and rounding as hit testing.
        let pixels = unsafe { std::slice::from_raw_parts_mut(self.bits.cast::<u32>(), width * height) };
        for (i, sprite) in self.sprites.iter().enumerate() {
            let Some([l, t, r, b]) = changes.dirty[i] else { continue };
            let [left, top, right, bottom] = [l, t, r, b].map(|edge| bounds.edge(edge));
            let src = sprite.frame(self.shown[i].expect("each dirty sprite has a frame"));
            for y in top..bottom {
                let row = ((bounds.logical(y) - t) * (r - l)) as usize;
                let start = y as usize * width;
                for x in left..right {
                    let cell = (bounds.logical(x) - l) as usize;
                    pixels[start + x as usize] = src[row + cell];
                }
            }
        }
        if let Some(f) = covered {
            self.feedback(Some(f))?;
            changes.dirty[MAX_SPRITES] = Some(f.rect);
        }
        Ok(changes)
    }

    fn revised(&self, commands: &[Draw<'_>]) -> io::Result<Option<Self>> {
        debug_assert!(self.feedback.is_none());
        let stamps = Stamp::record(commands);
        let changed = damage(&self.stamps, &stamps);
        let Some(mut area) = changed.into_iter().chain(self.sprites.iter().map(|s| s.rect)).reduce(union)
        else {
            return Ok(None);
        };
        let [l, t, r, b] = area;
        if (r - l) * (b - t) * 4 >= LOGICAL_WIDTH * LOGICAL_HEIGHT * 3 {
            area = WHOLE;
        }
        let mut frame = Self::blank(self.bounds)?;
        frame.stamps = stamps;
        if area != WHOLE {
            let [w, h] = self.bounds.size();
            check(unsafe { BitBlt(frame.dc, 0, 0, w, h, self.dc, 0, 0, SRCCOPY) } != 0)?;
            let [l, t, r, b] = area.map(|edge| self.bounds.edge(edge));
            let kind = unsafe { IntersectClipRect(frame.dc, l, t, r, b) };
            check(matches!(kind, SIMPLEREGION | COMPLEXREGION))?;
        }
        frame.paint(commands, area)?;
        if area != WHOLE {
            check(unsafe { SelectClipRgn(frame.dc, null_mut()) } != 0)?;
        }
        Ok(Some(frame))
    }

    fn paint(&mut self, commands: &[Draw<'_>], area: [i32; 4]) -> io::Result<()> {
        let bounds = self.bounds;
        let dc = self.dc;
        let brush = unsafe { GetStockObject(DC_BRUSH) };
        check(unsafe { SetBkMode(dc, TRANSPARENT as i32) } != 0)?;
        for command in commands {
            let [l, t, r, b] = command.rect;
            if r <= area[0] || b <= area[1] || l >= area[2] || t >= area[3] {
                continue;
            }
            let color = command.rgb.swap_bytes() >> 8;
            let [left, top, right, bottom] = command.rect.map(|n| bounds.edge(n));
            let mut rect = RECT { left, top, right, bottom };
            if let Some((size, weight, text)) = command.label {
                check(unsafe { SetTextColor(dc, color) } != u32::MAX)?;
                let label: Vec<u16> = text.encode_utf16().collect();
                let format = DT_END_ELLIPSIS | DT_NOPREFIX | DT_SINGLELINE | DT_VCENTER;
                let font = unsafe {
                    CreateFontW(
                        -bounds.font(size),
                        0,
                        0,
                        0,
                        weight,
                        0,
                        0,
                        0,
                        DEFAULT_CHARSET as u32,
                        0,
                        0,
                        ANTIALIASED_QUALITY as u32,
                        0,
                        w!("Segoe UI"),
                    )
                };
                check(!font.is_null())?;
                let old = unsafe { SelectObject(dc, font) };
                let height = if old.is_null() {
                    0
                } else {
                    let height =
                        unsafe { DrawTextW(dc, label.as_ptr(), label.len() as i32, &mut rect, format) };
                    unsafe {
                        SelectObject(dc, old);
                    }
                    height
                };
                unsafe {
                    DeleteObject(font);
                }
                check(height != 0)?;
            } else {
                check(unsafe { SetDCBrushColor(dc, color) } != u32::MAX)?;
                check(unsafe { FillRect(dc, &rect, brush) } != 0)?;
            }
        }
        check(unsafe { GdiFlush() } != 0)?;
        Ok(())
    }

    fn feedback(&mut self, next: Option<Feedback>) -> io::Result<()> {
        if self.feedback == next {
            return Ok(());
        }
        check(unsafe { GdiFlush() } != 0)?;
        let [width, height] = self.bounds.size().map(|n| n as usize);
        let stride = width * 4;
        // Only the owner thread touches the DIB, between the GDI flush and the next paint.
        let bits = unsafe { std::slice::from_raw_parts_mut(self.bits, stride * height) };
        let edges = |f: Feedback| f.rect.map(|edge| self.bounds.edge(edge) as usize);
        if let Some(old) = self.feedback.take() {
            let [l, t, r, b] = edges(old);
            let rows = bits[t * stride..b * stride].chunks_exact_mut(stride);
            for (line, saved) in rows.zip(self.underlay.chunks_exact((r - l) * 4)) {
                line[l * 4..r * 4].copy_from_slice(saved);
            }
            self.underlay.clear();
        }
        if let Some(f) = next {
            let [l, t, r, b] = edges(f);
            let rim = self.bounds.edge(1) as usize;
            let sample = (t + 2 * rim).min(b - 1) * stride + ((l + r) / 2) * 4;
            let [blue, green, red] = [0, 1, 2].map(|i| u32::from(bits[sample + i]));
            let light = red * 3 + green * 6 + blue >= 1280;
            self.underlay.reserve((r - l) * (b - t) * 4);
            for y in t..b {
                let line = &mut bits[y * stride + l * 4..y * stride + r * 4];
                self.underlay.extend_from_slice(line);
                let cap = y - t < rim || b - y <= rim;
                for (x, pixel) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    let edge = cap || x < rim || r - l - x <= rim;
                    let shift = (if edge { 2 } else { 4 }) - u32::from(f.pressed);
                    for value in &mut pixel[..3] {
                        if light {
                            *value -= *value >> shift;
                        } else {
                            *value += (255 - *value) >> shift;
                        }
                    }
                }
            }
            self.feedback = Some(f);
        }
        Ok(())
    }

    pub fn pixels(&self) -> &[u8] {
        // This top-down 32-bit DIB lives until Drop. Reads follow a flush of its owner's GDI batch.
        let [w, h] = self.bounds.size();
        unsafe { std::slice::from_raw_parts(self.bits, (w * h * 4) as usize) }
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        if !self.previous.is_null() {
            unsafe {
                SelectObject(self.dc, self.previous);
            }
        }
        if !self.dc.is_null() {
            unsafe {
                DeleteDC(self.dc);
            }
        }
        if !self.bitmap.is_null() {
            unsafe {
                DeleteObject(self.bitmap);
            }
        }
    }
}

pub struct Pane {
    hwnd: HWND,
    current: Frame,
    pointer: Pointer,
    tracking_leave: bool,
}

impl Pane {
    pub fn open(first: Frame) -> io::Result<Self> {
        Self::create(first, false)
    }
    pub fn at_rest(first: Frame) -> io::Result<Self> {
        Self::create(first, true)
    }
    pub fn bounds(&self) -> Bounds {
        self.current.bounds
    }
    fn create(first: Frame, reduced: bool) -> io::Result<Self> {
        let [left, top] = first.bounds.origin(reduced);
        let [width, height] = first.bounds.size();
        check(unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) } != 0)?;
        let class = WNDCLASSW {
            lpszClassName: w!("kw-pane-host"),
            lpfnWndProc: Some(window_proc),
            hInstance: unsafe { GetModuleHandleW(null()) },
            hCursor: unsafe { LoadCursorW(null_mut(), IDC_ARROW) },
            ..Default::default()
        };
        check(unsafe { RegisterClassW(&class) } != 0)?;
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
                class.lpszClassName,
                w!("Vignette preview"),
                WS_POPUP,
                left,
                top,
                width,
                height,
                null_mut(),
                null_mut(),
                class.hInstance,
                null(),
            )
        };
        check(!hwnd.is_null())?;
        let pane = Self { hwnd, current: first, pointer: Pointer::default(), tracking_leave: false };
        check(unsafe { SetLayeredWindowAttributes(hwnd, 0, 0, LWA_ALPHA) } != 0)?;
        pane.bind();
        unsafe {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        pane.paint()?;
        Ok(pane)
    }

    pub fn presented(&mut self, generation: u64, hits: Regions) {
        self.pointer.presented(generation, hits, unsafe { GetTickCount64() });
    }

    pub fn dispatch_presses(&mut self, mut pressed: impl FnMut(u64, u8)) -> io::Result<()> {
        pump(|msg| {
            if msg.hwnd != self.hwnd {
                return;
            }
            let (x, y) = logical_point(msg.lParam, self.bounds());
            match msg.message {
                WM_MOUSEMOVE => {
                    if !self.pointer.over(x, y) {
                        self.pointer.cancel();
                        return;
                    }
                    if !self.tracking_leave {
                        let mut leave = TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: self.hwnd,
                            ..Default::default()
                        };
                        self.tracking_leave = unsafe { TrackMouseEvent(&mut leave) } != 0;
                    }
                    if self.tracking_leave {
                        self.pointer.moved(x, y, msg.time, unsafe { GetTickCount64() });
                    } else {
                        self.pointer.cancel();
                    }
                    let hand = unsafe { LoadCursorW(null_mut(), IDC_HAND) };
                    if !hand.is_null() {
                        unsafe {
                            SetCursor(hand);
                        }
                    }
                }
                WM_MOUSEWHEEL => {
                    if let Some(delta) = wheel_delta(msg.wParam, msg.lParam, self.bounds())
                        && let Some((generation, token)) =
                            self.pointer.wheel(delta, msg.time, unsafe { GetTickCount64() })
                    {
                        pressed(generation, token);
                    }
                }
                WM_LBUTTONDOWN => {
                    self.pointer.down(x, y, msg.time, unsafe { GetTickCount64() });
                }
                WM_MOUSELEAVE => {
                    self.tracking_leave = false;
                    self.pointer.cancel();
                }
                WM_CANCELMODE | WM_CAPTURECHANGED | WM_CLOSE => self.pointer.cancel(),
                WM_LBUTTONUP => {
                    if let Some((generation, token)) =
                        self.pointer.up(x, y, msg.time, unsafe { GetTickCount64() })
                    {
                        pressed(generation, token);
                    }
                }
                _ => {}
            }
        });
        let old = self.current.feedback;
        let next = self.pointer.feedback();
        if old == next || self.closed() {
            return Ok(());
        }
        self.current.feedback(next)?;
        self.refresh([old, next].into_iter().flatten().map(|f| f.rect))
    }

    pub fn animate(&mut self, elapsed_ms: u64) -> io::Result<Option<Duration>> {
        let changes = self.current.animate(Some(elapsed_ms))?;
        if changes.dirty.iter().any(Option::is_some) {
            self.refresh(changes.dirty.into_iter().flatten())?;
        }
        Ok(changes.delay)
    }

    fn refresh(&self, regions: impl Iterator<Item = [i32; 4]>) -> io::Result<()> {
        for region in regions {
            let [left, top, right, bottom] = region.map(|edge| self.bounds().edge(edge));
            let rect = RECT { left, top, right, bottom };
            check(unsafe { InvalidateRect(self.hwnd, &rect, 0) } != 0)?;
        }
        check(unsafe { UpdateWindow(self.hwnd) } != 0)
    }

    pub fn closed(&self) -> bool {
        unsafe { IsWindow(self.hwnd) == 0 }
    }
    pub fn handle(&self) -> String {
        format!("{:x}", self.hwnd as usize)
    }
    fn bind(&self) {
        // The native window borrows the current DC. Rebind before dropping a previous frame.
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, self.current.dc as isize);
        }
    }
    fn paint(&self) -> io::Result<()> {
        check(unsafe { InvalidateRect(self.hwnd, null(), 0) } != 0)?;
        check(unsafe { UpdateWindow(self.hwnd) } != 0)?;
        self.verify()
    }
    pub fn redraw(&mut self, commands: &[Draw<'_>]) -> io::Result<()> {
        self.redraw_with_sprites(commands, Vec::new(), None)
    }

    pub fn redraw_with_sprites(
        &mut self,
        commands: &[Draw<'_>],
        sprites: Vec<Sprite>,
        elapsed_ms: Option<u64>,
    ) -> io::Result<()> {
        let decorated = self.current.feedback.is_some();
        self.current.feedback(None)?;
        let next = match self.current.revised(commands)? {
            Some(next) => next,
            None if !sprites.is_empty() => Frame::draw_at(commands, self.bounds())?,
            None if decorated => return self.paint(),
            None => return self.verify(),
        };
        self.present(next.with_sprites(sprites, elapsed_ms)?)
    }

    pub fn present(&mut self, next: Frame) -> io::Result<()> {
        if next.bounds != self.bounds() {
            return Err(io::Error::other("pane bounds changed mid-session"));
        }
        let previous = std::mem::replace(&mut self.current, next);
        self.bind();
        if let Err(error) = self.paint() {
            self.current = previous;
            self.bind();
            self.paint()?;
            return Err(error);
        }
        Ok(())
    }
    pub fn verify(&self) -> io::Result<()> {
        let copy = Frame::blank(self.bounds())?;
        check(unsafe { SendMessageW(self.hwnd, WM_PRINTCLIENT, copy.dc as usize, 4) } != 0)?;
        check(unsafe { GdiFlush() } != 0)?;
        if copy.pixels() != self.current.pixels() {
            return Err(io::Error::other("window pixels differ from scene"));
        }
        if unsafe { GetForegroundWindow() } == self.hwnd {
            return Err(io::Error::other("pane took focus"));
        }
        Ok(())
    }
    pub fn verify_landing(&self) -> io::Result<()> {
        let mut rect = RECT::default();
        let mut alpha = 0;
        let mut flags = 0;
        check(unsafe { GetWindowRect(self.hwnd, &mut rect) } != 0)?;
        check(unsafe { GetLayeredWindowAttributes(self.hwnd, null_mut(), &mut alpha, &mut flags) } != 0)?;
        if [rect.left, rect.top, rect.right, rect.bottom] != self.bounds().rect()
            || flags & LWA_ALPHA == 0
            || alpha != 255
        {
            return Err(io::Error::other("unexpected window placement or opacity"));
        }
        self.verify()
    }
}

impl Drop for Pane {
    fn drop(&mut self) {
        if !self.closed() {
            unsafe {
                DestroyWindow(self.hwnd);
            }
        }
    }
}

fn wheel_delta(wparam: WPARAM, lparam: LPARAM, bounds: Bounds) -> Option<i16> {
    let [l, t, r, b] = bounds.rect();
    let x = lparam as i16 as i32;
    let y = (lparam >> 16) as i16 as i32;
    let delta = (wparam >> 16) as i16;
    (wparam & 0xffff == 0 && delta != 0 && (l..r).contains(&x) && (t..b).contains(&y)).then_some(delta)
}

fn logical_point(lparam: LPARAM, bounds: Bounds) -> (i32, i32) {
    let x = lparam as i16 as i32;
    let y = (lparam >> 16) as i16 as i32;
    (bounds.logical(x), bounds.logical(y))
}

fn client(hwnd: HWND) -> Option<Bounds> {
    let mut rect = RECT::default();
    if unsafe { GetClientRect(hwnd, &mut rect) } == 0 {
        return None;
    }
    Bounds::from_size(rect.right, rect.bottom)
}

fn on_close(x: i32, y: i32, bounds: Bounds) -> bool {
    let [l, t, r, b] = CLOSE.map(|v| bounds.edge(v));
    (l..r).contains(&x) && (t..b).contains(&y)
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let draw = |target: HDC| {
        let source = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as HDC;
        if source.is_null() {
            return 0;
        }
        let Some(bounds) = client(hwnd) else {
            return 0;
        };
        let [w, h] = bounds.size();
        unsafe { BitBlt(target, 0, 0, w, h, source, 0, 0, SRCCOPY) }
    };
    match msg {
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let target = unsafe { BeginPaint(hwnd, &mut paint) };
            draw(target);
            unsafe {
                EndPaint(hwnd, &paint);
            }
            0
        }
        WM_PRINTCLIENT => draw(wparam as HDC) as LRESULT,
        WM_CLOSE => {
            unsafe {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_LBUTTONUP
            if client(hwnd)
                .is_some_and(|b| on_close(lparam as i16 as i32, (lparam >> 16) as i16 as i32, b)) =>
        {
            unsafe {
                DestroyWindow(hwnd);
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ignores_wheel_outside_the_client_and_modified_scroll() {
        let bounds = Bounds::parse("-45,-20,714,459").unwrap();
        let point = |x: i32, y: i32| ((y as isize) << 16) | (x as u16 as isize);
        let delta = (-120_i16 as u16 as usize) << 16;
        assert_eq!(wheel_delta(delta, point(-45, -20), bounds), Some(-120));
        assert_eq!(wheel_delta(delta, point(668, 438), bounds), Some(-120));
        assert_eq!(wheel_delta(delta, point(669, 438), bounds), None);
        assert_eq!(wheel_delta(delta, point(-45, 439), bounds), None);
        assert_eq!(wheel_delta(delta, point(-46, -20), bounds), None);
        assert_eq!(wheel_delta(delta | 8, point(-45, -20), bounds), None);
    }

    #[test]
    fn animation_damages_only_the_current_sprites_and_preserves_pointer_feedback() {
        let scene = "scene-v1 560 360\nfill 0 0 560 360 #113344\nsprite 10 40 2 1 0 60,60 #ff0000,#0000ff ABBA\nsprite 20 40 1 1 0 180,60 #ffff00,#00ffff AB";
        for unit in [40, 51, 80] {
            let bounds = Bounds::from_size(unit * 14, unit * 9).unwrap();
            let picture = crate::scene::picture(scene, crate::scene::Protocol::Animated).unwrap();
            let base = Frame::draw_at(&picture.draws, bounds).unwrap();
            let mut frame =
                Frame::draw_at(&picture.draws, bounds).unwrap().with_sprites(picture.sprites, None).unwrap();
            let at = |x, y| ((bounds.edge(y) * unit * 14 + bounds.edge(x)) * 4) as usize;
            let pixel =
                |frame: &Frame, x| <[u8; 3]>::try_from(&frame.pixels()[at(x, 40)..at(x, 40) + 3]).unwrap();
            assert_eq!(frame.animate(None).unwrap().delay, None);
            assert_eq!(pixel(&frame, 10), [0, 0, 255]);
            let first = frame.animate(Some(58)).unwrap();
            assert_eq!(first.delay, Some(Duration::from_millis(2)));
            assert!(first.dirty.iter().all(Option::is_none));
            let held = Feedback { rect: [8, 38, 15, 44], pressed: true };
            frame.feedback(Some(held)).unwrap();
            let update = frame.animate(Some(61)).unwrap();
            assert_eq!(frame.feedback, Some(held));
            assert_eq!(update.dirty, [Some([10, 40, 12, 41]), None, None, Some(held.rect)]);
            assert_ne!(pixel(&frame, 10), [255, 0, 0]);
            frame.feedback(None).unwrap();
            assert_eq!(pixel(&frame, 10), [255, 0, 0]);
            assert_eq!(pixel(&frame, 11), [0, 0, 255]);
            assert_eq!(pixel(&frame, 12), pixel(&base, 12));
            let update = frame.animate(Some(181)).unwrap();
            assert_eq!(update.dirty, [None, Some([20, 40, 21, 41]), None, None]);
            assert_eq!(pixel(&frame, 20), [255, 255, 0]);
            let cleared = frame.revised(&picture.draws).unwrap().unwrap();
            assert!(cleared.pixels() == base.pixels());
        }
    }

    #[test]
    fn signed_client_coordinates_round_down_at_scaled_edges() {
        assert_eq!(logical_point((81 << 16) | 499, Bounds::DEFAULT), (249, 40));
        assert_eq!(logical_point(-1, Bounds::DEFAULT), (-1, -1));
    }

    #[test]
    fn paints_at_physical_size_and_picks_the_reserved_corner_at_fractional_scale() {
        let b = Bounds::parse("-25,44,714,459").unwrap();
        let scene =
            "scene-v1 560 360\nfill 0 0 560 360 #000000\nfill 12 1 1 1 #ff0000\nfill 559 359 1 1 #ff0000\n";
        let draws = crate::scene::parse(scene).unwrap();
        let frame = Frame::draw_at(&draws, b).unwrap();
        let px = frame.pixels();
        assert_eq!(px.len(), 714 * 459 * 4);
        let red = |x: usize, y: usize| px[4 * (y * 714 + x) + 2];
        assert_eq!(red(15, 2), 0);
        assert_eq!(red(16, 2), 255);
        assert_eq!(red(17, 2), 0);
        assert_eq!(red(713, 458), 255);
        assert_eq!(logical_point((2 << 16) | 16, b), (12, 1));
        assert!(on_close(669, 45, b));
        assert!(!on_close(668, 45, b));
        assert!(!on_close(669, 46, b));
    }

    #[test]
    fn feedback_follows_the_display_scale_and_restores_the_exact_underlay() {
        let scene = "scene-v1 560 360\nfill 0 0 560 360 #141414\nfill 0 80 560 280 #eeeeee\ntext 12 40 120 32 #facade 16 600 Hello";
        let draws = crate::scene::parse(scene).unwrap();
        for unit in [40, 51, 80] {
            let bounds = Bounds::from_size(unit * 14, unit * 9).unwrap();
            let mut frame = Frame::draw_at(&draws, bounds).unwrap();
            let base = frame.pixels().to_vec();
            let byte = |x, y| ((bounds.edge(y) * unit * 14 + bounds.edge(x)) * 4) as usize;
            let dark = Feedback { rect: [12, 40, 256, 80], pressed: false };
            let light = Feedback { rect: [12, 80, 256, 120], pressed: false };
            frame.feedback(Some(dark)).unwrap();
            let hover = frame.pixels().to_vec();
            assert!(hover[byte(12, 40)] > hover[byte(240, 60)]);
            assert!(hover[byte(240, 60)] > base[byte(240, 60)]);
            for outside in [byte(12, 40) - 4, byte(256, 40), byte(12, 80)] {
                assert_eq!(base[outside], hover[outside]);
            }
            frame.feedback(Some(Feedback { pressed: true, ..dark })).unwrap();
            assert!(frame.pixels()[byte(240, 60)] > hover[byte(240, 60)]);
            frame.feedback(Some(dark)).unwrap();
            assert!(frame.pixels() == hover);
            frame.feedback(Some(light)).unwrap();
            assert!(frame.pixels()[..byte(12, 80)] == base[..byte(12, 80)]);
            assert!(frame.pixels()[byte(240, 100)] < base[byte(240, 100)]);
            let corner = Feedback { rect: [559, 359, 560, 360], pressed: true };
            frame.feedback(Some(corner)).unwrap();
            assert!(frame.pixels()[byte(559, 359)] < base[byte(559, 359)]);
            frame.feedback(None).unwrap();
            assert!(frame.pixels() == base);
        }
    }

    #[test]
    fn clipped_replay_matches_fresh_pixels_across_edits_and_scales() {
        use crate::scene::{Protocol, picture};
        let header = "scene-v1 560 360\nfill 0 0 560 360 #123456\n";
        let mark = "text 76 92 190 18 #fff899 16 600 Delivered ✓ & waiting for a review\n";
        let first = "fill 88 91 30 32 #884421\n";
        let next = "fill 110 87 36 30 #00f0a7\n";
        let front = "fill 100 105 8 12 #aabbcc\n";
        let requests = [
            format!("{header}{first}{mark}{front}"),
            format!("{header}{next}{mark}{front}"),
            format!("{header}{next}{mark}"),
            format!("{header}{mark}{next}"),
            format!("{header}{mark}{next}hit 80 80 30 30 2\n"),
            format!("{header}{mark}{next}hit 90 70 30 30 3\n"),
            format!("{header}text 82 92 95 18 #fff000 13 400 Now\n{next}"),
            format!("{header}fill 559 359 1 1 #000000\n"),
            format!("{header}fill 559 359 1 1 #ffffff\n"),
            header.replace("#123456", "#789abc"),
            format!("{header}fill 14 51 532 83 #777144\n{mark}{next}"),
            format!("{header}{mark}fill 14 138 532 83 #777144\n{next}"),
            format!(
                "{header}{mark}fill 14 138 532 83 #777144\n{next}text 8 330 500 20 #fffabc 14 400 Esc Back\n"
            ),
        ];
        for unit in [40, 51, 80] {
            let bounds = Bounds::from_size(unit * 14, unit * 9).unwrap();
            let mut shown = Frame::draw_at(&crate::scene::parse(header).unwrap(), bounds).unwrap();
            for (index, source) in requests.iter().enumerate() {
                let next = picture(source, Protocol::Interactive).unwrap();
                let reference = Frame::draw_at(&next.draws, bounds).unwrap();
                let revised =
                    shown.revised(&next.draws).unwrap_or_else(|e| panic!("scale {unit} edit {index}: {e}"));
                assert_eq!(revised.is_none(), matches!(index, 4 | 5));
                if let Some(frame) = revised {
                    shown = frame;
                }
                assert!(shown.pixels() == reference.pixels(), "scale {unit}, edit {index}");
            }
        }
    }

    #[test]
    fn only_the_reserved_corner_dismisses_the_pane() {
        assert!(on_close(524 * SCALE, 0, Bounds::DEFAULT));
        assert!(on_close(W - 1, 36 * SCALE - 1, Bounds::DEFAULT));
        assert!(!on_close(524 * SCALE - 1, 0, Bounds::DEFAULT));
        assert!(!on_close(W - 1, 36 * SCALE, Bounds::DEFAULT));
        assert!(!on_close(W - 1, -1, Bounds::DEFAULT));
    }
}
