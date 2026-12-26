use super::*;
use windows::Win32::{
    Graphics::Dwm::DwmFlush,
    System::{
        Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED},
        LibraryLoader::GetModuleHandleW,
    },
};

struct TestWindow(HWND);
impl Drop for TestWindow {
    fn drop(&mut self) {
        // SAFETY: created and destroyed on this test thread.
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

fn settle() {
    let until = std::time::Instant::now() + std::time::Duration::from_millis(250);
    while std::time::Instant::now() < until {
        // Service the composition dispatcher without sending input.
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let _ = DwmFlush();
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// Only creates temporary nonactivating windows. Does not start DockApp,
/// device workers, taskbar management or settings persistence.
#[test]
#[ignore = "requires an interactive Windows 11 desktop with transparency enabled"]
fn live_glass_samples_windows() {
    // SAFETY: HWNDs and DCs are owned by this test thread and released below.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
        {
            let instance = HINSTANCE(GetModuleHandleW(None).unwrap().0);
            let background = TestWindow(
                CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
                    windows::core::w!("STATIC"),
                    windows::core::w!("DesktopUI glass test background"),
                    WS_POPUP | WS_VISIBLE,
                    80,
                    80,
                    320,
                    240,
                    None,
                    None,
                    instance,
                    None,
                )
                .unwrap(),
            );
            let renderer = TestWindow(AcrylicBackdrop::create(true).unwrap());
            SetWindowPos(
                renderer.0,
                HWND_TOPMOST,
                100,
                100,
                280,
                200,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
            .unwrap();
            let mut glass = AcrylicBackdrop::with_wallpaper(0.0);
            glass.set_tint(0);
            assert!(glass.show(renderer.0, 100, 100, 280, 200, 40, false));
            assert!(
                glass.can_fade(),
                "Composition initialization failed; DWM fallback selected"
            );
            let sample = |color: COLORREF| {
                let dc = GetDC(background.0);
                let brush = CreateSolidBrush(color);
                FillRect(
                    dc,
                    &RECT {
                        left: 0,
                        top: 0,
                        right: 320,
                        bottom: 240,
                    },
                    brush,
                );
                let _ = DeleteObject(brush);
                ReleaseDC(background.0, dc);
                settle();
                let screen = GetDC(None);
                let value = GetPixel(screen, 240, 200).0;
                ReleaseDC(None, screen);
                value
            };
            settle();
            let red = sample(COLORREF(0x000000ff));
            let blue = sample(COLORREF(0x00ff0000));
            eprintln!("live glass samples: red={red:06x}, blue={blue:06x}");
            assert!(
                (red & 255) > (blue & 255) + 200,
                "Backdrop did not follow the red window"
            );
            assert!(
                ((blue >> 16) & 255) > ((red >> 16) & 255) + 200,
                "Backdrop did not follow the blue window"
            );
            // The left half changes to red. A sharp transparent window would
            // show pure red/blue either side of x=240; real blur mixes both.
            let dc = GetDC(background.0);
            let brush = CreateSolidBrush(COLORREF(0x000000ff));
            FillRect(
                dc,
                &RECT {
                    left: 0,
                    top: 0,
                    right: 160,
                    bottom: 240,
                },
                brush,
            );
            let _ = DeleteObject(brush);
            ReleaseDC(background.0, dc);
            settle();
            let screen = GetDC(None);
            let left = GetPixel(screen, 236, 200).0;
            let right = GetPixel(screen, 244, 200).0;
            let corner = GetPixel(screen, 101, 101).0;
            ReleaseDC(None, screen);
            eprintln!("blur edge: left={left:06x}, right={right:06x}, corner={corner:06x}");
            for pixel in [left, right] {
                assert!(
                    (pixel & 255) > 20 && ((pixel >> 16) & 255) > 20,
                    "Sharp edge was not blurred"
                );
            }
            assert_eq!(
                corner, 0x000000ff,
                "Rounded corner must expose the source unblurred"
            );
            // The panels' own blur holds back white under dark glass and black under
            // light glass, and leaves the other end alone.
            glass.set_blur_sigma(Some(crate::controls::QUICK_BLUR_SIGMA));
            for light in [false, true] {
                assert!(glass.show(renderer.0, 100, 100, 280, 200, 40, light));
                assert!(glass.can_fade(), "The blur effect was not accepted");
                let white = sample(COLORREF(0x00ffffff)) & 255;
                let black = sample(COLORREF(0)) & 255;
                eprintln!("glass limits: light={light}, white={white}, black={black}");
                let expected = if light { (255, 128) } else { (128, 0) };
                // The desktop around this small window bleeds into the blur a little.
                assert!(white.abs_diff(expected.0) < 30, "white came out as {white}");
                assert!(black.abs_diff(expected.1) < 30, "black came out as {black}");
            }
            glass.hide();
            assert!(!glass.active());
        }
        CoUninitialize();
    }
}

pub(crate) fn screen_pixel(x: i32, y: i32) -> u32 {
    // SAFETY: the screen DC is borrowed only for this sample and released.
    unsafe {
        let dc = GetDC(None);
        let color = GetPixel(dc, x, y).0;
        ReleaseDC(None, dc);
        color
    }
}
