#![cfg(windows)]

use pane_host::{
    scene,
    win32::{self, Frame, Pane, Wake},
};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Gdi::{
    CreateBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetPixel, SelectObject,
};
use windows_sys::Win32::System::StationsAndDesktops::{
    CloseDesktop, CreateDesktopW, DESKTOP_CREATEWINDOW, DESKTOP_READOBJECTS, DESKTOP_WRITEOBJECTS,
    GetThreadDesktop, SetThreadDesktop,
};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    PostMessageW, SendMessageW, WM_CLOSE, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_PRINTCLIENT,
};

fn target_pixel(hwnd: HWND) -> u32 {
    let dc = unsafe { CreateCompatibleDC(null_mut()) };
    assert!(!dc.is_null());
    let bitmap = unsafe { CreateBitmap(64, 64, 1, 32, null()) };
    assert!(!bitmap.is_null());
    let old = unsafe { SelectObject(dc, bitmap) };
    assert!(!old.is_null());
    assert_ne!(unsafe { SendMessageW(hwnd, WM_PRINTCLIENT, dc as usize, 4) }, 0);
    let color = unsafe { GetPixel(dc, 20, 20) };
    unsafe { SelectObject(dc, old) };
    unsafe { DeleteObject(bitmap) };
    unsafe { DeleteDC(dc) };
    assert_ne!(color, u32::MAX);
    color
}

fn press_across_a_target_only_change(window: &mut Pane, hwnd: HWND) {
    let scene = "scene-v1 560 360\nfill 0 0 560 360 #1f2335\nhit 5 5 20 20 1\n";
    let frame = scene::picture(scene, scene::Protocol::Interactive).unwrap();
    window.redraw(&frame.draws).unwrap();
    window.presented(1, frame.hits);
    let base = target_pixel(hwnd);
    std::thread::sleep(std::time::Duration::from_millis(40));
    let point = (20 << 16) | 20;
    assert_ne!(unsafe { PostMessageW(hwnd, WM_LBUTTONDOWN, 1, point) }, 0);
    window.dispatch_presses(|_, _| panic!("press without release")).unwrap();
    window.verify().unwrap();
    assert_ne!(target_pixel(hwnd), base);
    window.redraw(&frame.draws).unwrap();
    window.presented(2, scene::Regions::default());
    assert_eq!(target_pixel(hwnd), base);
    assert_ne!(unsafe { PostMessageW(hwnd, WM_LBUTTONUP, 0, point) }, 0);
    window.dispatch_presses(|_, _| panic!("press crossed a frame")).unwrap();
}

fn animated_under_a_held_press(window: &mut Pane, hwnd: HWND) {
    let scene = "scene-v1 560 360\nfill 0 0 560 360 #1f2335\nhit 5 5 20 20 7\nsprite 10 10 1 1 60 60,60 #ff0000,#0000ff AB";
    let frame = scene::picture(scene, scene::Protocol::Animated).unwrap();
    window.redraw_with_sprites(&frame.draws, frame.sprites, None).unwrap();
    window.presented(3, frame.hits);
    assert_eq!(target_pixel(hwnd), 0x0000ff);
    std::thread::sleep(std::time::Duration::from_millis(40));
    let point = (20 << 16) | 20;
    assert_ne!(unsafe { PostMessageW(hwnd, WM_LBUTTONDOWN, 1, point) }, 0);
    window.dispatch_presses(|_, _| panic!("press without release")).unwrap();
    let held_red = target_pixel(hwnd);
    assert_ne!(held_red, 0x0000ff);
    assert_eq!(window.animate(0).unwrap(), Some(std::time::Duration::from_millis(60)));
    window.verify().unwrap();
    assert_ne!(target_pixel(hwnd), held_red);
    assert_ne!(target_pixel(hwnd), 0xff0000);
    assert_ne!(unsafe { PostMessageW(hwnd, WM_LBUTTONUP, 0, point) }, 0);
    let mut presses = Vec::new();
    window.dispatch_presses(|at, token| presses.push((at, token))).unwrap();
    assert_eq!(presses, [(3, 7)]);
    assert_eq!(target_pixel(hwnd), 0xff0000);
    window.redraw(&frame.draws).unwrap();
    assert_eq!(window.animate(200).unwrap(), None);
    assert_eq!(target_pixel(hwnd), 0x35231f);
}

fn picture(label: &str) -> Frame {
    let words =
        format!("scene-v1 560 360\nfill 0 0 560 360 #1f2335\ntext 20 20 220 30 #a4accd 16 600 {label}\n");
    Frame::draw(&scene::parse(&words).unwrap()).unwrap()
}

#[test]
fn a_hidden_window_repaints_in_place_and_dismisses_on_native_close() {
    let original = unsafe { GetThreadDesktop(GetCurrentThreadId()) };
    let name: Vec<u16> = format!("vignette-test-{}\0", std::process::id()).encode_utf16().collect();
    let access = DESKTOP_CREATEWINDOW | DESKTOP_READOBJECTS | DESKTOP_WRITEOBJECTS;
    let desk = unsafe { CreateDesktopW(name.as_ptr(), null(), null(), 0, access, null()) };
    assert!(!desk.is_null(), "{}", std::io::Error::last_os_error());
    assert_ne!(unsafe { SetThreadDesktop(desk) }, 0);
    let first = picture("First");
    let second = picture("✓ Delivered");
    assert_ne!(first.pixels(), second.pixels());
    let mut window = Pane::open(first).unwrap();
    let original_handle = window.handle();
    window.present(second).unwrap();
    assert_eq!(window.handle(), original_handle);
    let hwnd = usize::from_str_radix(&original_handle, 16).unwrap() as HWND;
    press_across_a_target_only_change(&mut window, hwnd);
    animated_under_a_held_press(&mut window, hwnd);
    let wake = Wake::new().unwrap();
    assert_ne!(unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) }, 0);
    wake.wait(Some(std::time::Duration::from_millis(250))).unwrap();
    win32::dispatch();
    assert!(window.closed());
    drop(window);
    assert_ne!(unsafe { SetThreadDesktop(original) }, 0);
    assert_ne!(unsafe { CloseDesktop(desk) }, 0);
}
