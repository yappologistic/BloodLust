//! A window that somebody has to see now.

/// Puts the windows of this program that have `title` above all others, as soon as they are there.
///
/// Windows lets no program take the front from the one that a person works with: a window that asks
/// for it only blinks in the taskbar, and opens behind the browser that has just sent a link. This
/// leaves the keyboard where it is, and does nothing over a game or a film that fills the screen. On
/// other systems the window manager decides.
pub fn to_the_top(title: &'static str) {
    #[cfg(windows)]
    let _ = std::thread::Builder::new()
        .name("front".into())
        .stack_size(256 * 1024)
        .spawn(move || windows::raise(windows::CLASS, title, windows::is_screen_taken));
    #[cfg(not(windows))]
    let _ = title;
}

/// Where a window of this size has to begin to be in the middle of the main screen, in points. Nothing
/// where the system does that by itself.
pub fn middle_of_screen(size: (f32, f32)) -> Option<(f64, f64)> {
    #[cfg(windows)]
    let place = windows::middle(size);
    #[cfg(not(windows))]
    let place = {
        let _ = size;
        None
    };
    place
}

#[cfg(windows)]
mod windows {
    use std::ptr::null_mut;
    use std::thread::sleep;
    use std::time::Duration;

    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
    use windows_sys::Win32::UI::Shell::{
        QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
        SHQueryUserNotificationState,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowExW, GetSystemMetrics, GetWindowThreadProcessId, HWND_NOTOPMOST, HWND_TOPMOST,
        IsIconic, IsWindowVisible, SM_CXFULLSCREEN, SM_CYFULLSCREEN, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSIZE, SetWindowPos,
    };

    /// How Rune calls its windows.
    pub(super) const CLASS: &str = "RuneWindow";
    /// A window that comes back from the tray needs a moment.
    const LOOK: Duration = Duration::from_millis(100);
    const TRIES: usize = 30;
    const MOST: usize = 16;

    #[expect(unsafe_code, reason = "std knows no screens")]
    pub(super) fn middle((wide, high): (f32, f32)) -> Option<(f64, f64)> {
        // SAFETY: the calls take plain values.
        let (dots, across, down) = unsafe {
            (
                GetDpiForSystem(),
                GetSystemMetrics(SM_CXFULLSCREEN),
                GetSystemMetrics(SM_CYFULLSCREEN),
            )
        };
        let points = |pixels: i32| f64::from(pixels) * 96.0 / f64::from(dots);
        let place = |room: i32, own: f32| ((points(room) - f64::from(own)) / 2.0).max(0.0);
        (dots > 0 && across > 0 && down > 0).then(|| (place(across, wide), place(down, high)))
    }

    /// Whether something fills the screen that nobody wants to have covered.
    #[expect(unsafe_code, reason = "std does not know what is on the screen")]
    pub(super) fn is_screen_taken() -> bool {
        let mut state = 0;
        // SAFETY: `state` is ours.
        let known = unsafe { SHQueryUserNotificationState(&raw mut state) } >= 0;
        let taken = [
            QUNS_BUSY,
            QUNS_PRESENTATION_MODE,
            QUNS_RUNNING_D3D_FULL_SCREEN,
        ];
        known && taken.contains(&state)
    }

    /// `is_taken` is asked each time, since a game may start while this waits for the window.
    pub(super) fn raise(class: &str, title: &str, is_taken: impl Fn() -> bool) {
        for _ in 0..TRIES {
            sleep(LOOK);
            if is_taken() {
                return;
            }
            let seen = own(class, title);
            for &window in &seen {
                lift(window);
            }
            if !seen.is_empty() {
                return;
            }
        }
    }

    /// The windows of this program with this title that can be seen.
    #[expect(unsafe_code, reason = "std knows no windows")]
    fn own(class: &str, title: &str) -> Vec<HWND> {
        let [class, title] = [class, title].map(wide);
        let mut seen = Vec::new();
        let mut last = null_mut();
        // They may change their order meanwhile, and nobody should go round for ever.
        for _ in 0..MOST {
            // SAFETY: both texts end with a zero and outlive the call.
            last = unsafe { FindWindowExW(null_mut(), last, class.as_ptr(), title.as_ptr()) };
            if last.is_null() {
                break;
            }
            let mut process = 0;
            // SAFETY: a window that is gone by now is an answer, too, and `process` is ours.
            let shown = unsafe {
                GetWindowThreadProcessId(last, &raw mut process);
                process == GetCurrentProcessId()
                    && IsWindowVisible(last) != 0
                    && IsIconic(last) == 0
            };
            if shown {
                seen.push(last);
            }
        }
        seen
    }

    /// As Windows reads it, with a zero at the end.
    pub(super) fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Above all others for a moment, and then the first among them.
    #[expect(unsafe_code, reason = "std knows no windows")]
    fn lift(window: HWND) {
        for place in [HWND_TOPMOST, HWND_NOTOPMOST] {
            // SAFETY: the call takes plain values, and refuses a window that is gone.
            unsafe {
                SetWindowPos(
                    window,
                    place,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, GW_HWNDNEXT, GWL_EXSTYLE, GetWindow, GetWindowLongPtrW,
        WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
    };

    use super::middle_of_screen;
    use super::windows::{raise, wide};

    const CLASS: &str = "STATIC";

    #[expect(unsafe_code, reason = "std knows no windows")]
    fn open(title: &str) -> HWND {
        let [class, title] = [CLASS, title].map(wide);
        // SAFETY: both texts end with a zero and outlive the call, and the rest may be null.
        let window = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                title.as_ptr(),
                WS_POPUP | WS_VISIBLE,
                0,
                0,
                9,
                9,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            )
        };
        assert!(!window.is_null());
        window
    }

    #[expect(unsafe_code, reason = "std knows no windows")]
    fn is_above(one: HWND, other: HWND) -> bool {
        let mut below = one;
        while !below.is_null() && below != other {
            // SAFETY: the call takes plain values, and refuses a window that is gone.
            below = unsafe { GetWindow(below, GW_HWNDNEXT) };
        }
        below == other
    }

    #[test]
    fn a_larger_window_begins_further_out() {
        let (small, large) = (
            middle_of_screen((100.0, 100.0)),
            middle_of_screen((300.0, 200.0)),
        );
        let ((x, y), (left, top)) = (small.unwrap(), large.unwrap());
        assert!((x - left - 100.0).abs() < 0.01 && (y - top - 50.0).abs() < 0.01);
    }

    #[test]
    #[expect(unsafe_code, reason = "std knows no windows")]
    fn a_window_comes_above_the_others_and_does_not_stay_there_for_ever() {
        let asks = open("bloodlust asks");
        let browser = open("bloodlust browser");
        assert!(is_above(browser, asks));
        raise(CLASS, "bloodlust asks", || true);
        assert!(is_above(browser, asks));
        raise(CLASS, "bloodlust asks", || false);
        assert!(is_above(asks, browser));
        // SAFETY: the calls take plain values, and both windows are of this thread.
        let style = unsafe { GetWindowLongPtrW(asks, GWL_EXSTYLE) };
        assert_eq!(
            isize::try_from(WS_EX_TOPMOST).map(|flag| style & flag),
            Ok(0)
        );
        for window in [asks, browser] {
            // SAFETY: as above.
            unsafe { DestroyWindow(window) };
        }
    }
}
