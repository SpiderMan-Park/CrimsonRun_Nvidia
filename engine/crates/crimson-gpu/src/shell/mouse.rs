//! Mouse look on the window that presents the title. Windows delivers relative
//! counts while that window is active. GameInput exposes them as a right stick.

use std::collections::VecDeque;
use std::io;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_F2};
use windows_sys::Win32::UI::Input::{
    GetRawInputData, GetRegisteredRawInputDevices, MOUSE_MOVE_ABSOLUTE, MOUSE_VIRTUAL_DESKTOP,
    RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RAWMOUSE, RID_INPUT, RIDEV_REMOVE, RIM_TYPEMOUSE,
    RegisterRawInputDevices,
};
use windows_sys::Win32::UI::WindowsAndMessaging as wm;

const USAGE_PAGE_GENERIC: u16 = 1;
const USAGE_MOUSE: u16 = 2;
const DEVICE_BYTES: u32 = size_of::<RAWINPUTDEVICE>() as u32;
// Keep motion long enough for a title running around ten frames per second to
// see short bursts. Expire it by wall time, even while a frame is late.
const MOTION_WINDOW: Duration = Duration::from_millis(120);
const CLICK_WINDOW: Duration = Duration::from_millis(55);
const FULL_STICK_COUNTS: f32 = 150.0;
const STICK_DEAD_ZONE: f32 = 0.25;

#[derive(Clone, Copy)]
struct Settings {
    enabled: bool,
    sensitivity: f32,
    invert_y: bool,
}

static SETTINGS: LazyLock<Settings> = LazyLock::new(|| Settings {
    enabled: std::env::var_os("CRIMSON_MOUSE_LOOK").is_none_or(|value| value != "0"),
    sensitivity: std::env::var("CRIMSON_MOUSE_SENS")
        .ok()
        .and_then(|value| value.trim().parse::<f32>().ok())
        .filter(|value| value.is_finite() && *value > 0.0)
        .unwrap_or(1.0),
    invert_y: std::env::var_os("CRIMSON_MOUSE_INVERT_Y").is_some_and(|value| value == "1"),
});

static PROFILE_MOUSE_SCALE: AtomicU32 = AtomicU32::new(1.0_f32.to_bits());

pub fn mouse_look_enabled() -> bool {
    SETTINGS.enabled
}

pub fn set_profile_mouse_scale(multiplier: f32) {
    PROFILE_MOUSE_SCALE.store(multiplier.to_bits(), Ordering::Relaxed);
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Registration {
    flags: u32,
    window: usize,
}

impl Registration {
    fn foreground(window: usize) -> Self {
        Self { flags: 0, window }
    }

    fn install(self) -> io::Result<()> {
        let device = RAWINPUTDEVICE {
            usUsagePage: USAGE_PAGE_GENERIC,
            usUsage: USAGE_MOUSE,
            dwFlags: self.flags,
            hwndTarget: self.window as HWND,
        };
        // SAFETY: the struct is initialized and lives through registration.
        if unsafe { RegisterRawInputDevices(&device, 1, DEVICE_BYTES) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

fn registered_mouse() -> io::Result<Option<Registration>> {
    let mut count = 0;
    // SAFETY: with no buffer, the API reports the count through `count`.
    let result = unsafe { GetRegisteredRawInputDevices(null_mut(), &mut count, DEVICE_BYTES) };
    if result == u32::MAX {
        return Err(io::Error::last_os_error());
    }
    if count == 0 {
        return Ok(None);
    }
    let mut devices = vec![RAWINPUTDEVICE::default(); count as usize];
    // SAFETY: the buffer holds the count supplied to the API.
    let written =
        unsafe { GetRegisteredRawInputDevices(devices.as_mut_ptr(), &mut count, DEVICE_BYTES) };
    if written == u32::MAX {
        return Err(io::Error::last_os_error());
    }
    Ok(devices
        .into_iter()
        .take(written as usize)
        .find(|device| device.usUsagePage == USAGE_PAGE_GENERIC && device.usUsage == USAGE_MOUSE)
        .map(|device| Registration {
            flags: device.dwFlags,
            window: device.hwndTarget as usize,
        }))
}

struct Capture {
    window: usize,
    previous: Option<Registration>,
}

impl Capture {
    fn restore_registration(&self) {
        if registered_mouse()
            .is_ok_and(|current| current == Some(Registration::foreground(self.window)))
        {
            let previous = self.previous.unwrap_or(Registration {
                flags: RIDEV_REMOVE,
                window: 0,
            });
            if let Err(error) = previous.install() {
                tracing::warn!(%error, "could not restore the mouse registration");
            }
        }
    }

    fn release(self) {
        self.restore_registration();
        // SAFETY: remove our clip. Only restore the visible cursor while this
        // window still owns the foreground.
        unsafe {
            wm::ClipCursor(null());
            if wm::GetForegroundWindow() as usize == self.window {
                wm::SetCursor(wm::LoadCursorW(null_mut(), wm::IDC_ARROW));
            }
        }
    }
}

#[derive(Default)]
struct Motion {
    pending: Option<(Instant, [i64; 2])>,
    samples: VecDeque<(Instant, [i64; 2])>,
    absolute: Option<(usize, bool, [i32; 2])>,
    buttons: [bool; 3],
    clicked: [Option<Instant>; 3],
    wheel: i32,
}

impl Motion {
    fn record(&mut self, now: Instant, delta: [i64; 2]) {
        if delta == [0; 2] {
            return;
        }
        let mut sum = self
            .pending
            .take()
            .filter(|(then, _)| now.saturating_duration_since(*then) < MOTION_WINDOW)
            .map_or([0; 2], |(_, sum)| sum);
        for axis in 0..2 {
            sum[axis] = sum[axis].saturating_add(delta[axis]);
        }
        self.pending = Some((now, sum));
    }

    fn totals(&mut self, now: Instant) -> [i64; 2] {
        if let Some(pending) = self.pending.take() {
            self.samples.push_back(pending);
        }
        while self
            .samples
            .front()
            .is_some_and(|(then, _)| now.saturating_duration_since(*then) >= MOTION_WINDOW)
        {
            self.samples.pop_front();
        }
        self.samples.iter().fold([0i64; 2], |sum, (_, counts)| {
            [
                sum[0].saturating_add(counts[0]),
                sum[1].saturating_add(counts[1]),
            ]
        })
    }

    fn delta(&mut self, mouse: RAWMOUSE, device: usize) -> [i64; 2] {
        let xy = [mouse.lLastX, mouse.lLastY];
        if mouse.usFlags & MOUSE_MOVE_ABSOLUTE == 0 {
            self.absolute = None;
            return xy.map(i64::from);
        }
        // Absolute devices report normalized positions. Use differences only
        // between two samples from the same device and coordinate space.
        let desktop = mouse.usFlags & MOUSE_VIRTUAL_DESKTOP != 0;
        let previous = self.absolute.replace((device, desktop, xy));
        let Some((previous_device, previous_desktop, origin)) = previous else {
            return [0; 2];
        };
        if previous_device != device || previous_desktop != desktop {
            return [0; 2];
        }
        let metrics = if desktop {
            [wm::SM_CXVIRTUALSCREEN, wm::SM_CYVIRTUALSCREEN]
        } else {
            [wm::SM_CXSCREEN, wm::SM_CYSCREEN]
        };
        std::array::from_fn(|axis| {
            // SAFETY: these system metrics return pixel dimensions.
            let pixels = unsafe { wm::GetSystemMetrics(metrics[axis]) };
            let change = xy[axis].clamp(0, 65535) - origin[axis].clamp(0, 65535);
            (f64::from(change) * f64::from(pixels) / 65535.0).round() as i64
        })
    }

    fn record_buttons(&mut self, now: Instant, mouse: RAWMOUSE) {
        // SAFETY: usButtonFlags and usButtonData are the documented fields
        // of RAWMOUSE's button union.
        let buttons = unsafe { mouse.Anonymous.Anonymous };
        let flags = u32::from(buttons.usButtonFlags);
        for (index, (down, up)) in [
            (wm::RI_MOUSE_LEFT_BUTTON_DOWN, wm::RI_MOUSE_LEFT_BUTTON_UP),
            (wm::RI_MOUSE_RIGHT_BUTTON_DOWN, wm::RI_MOUSE_RIGHT_BUTTON_UP),
            (
                wm::RI_MOUSE_MIDDLE_BUTTON_DOWN,
                wm::RI_MOUSE_MIDDLE_BUTTON_UP,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            if flags & down != 0 {
                self.buttons[index] = true;
                self.clicked[index] = Some(now);
            }
            if flags & up != 0 {
                self.buttons[index] = false;
            }
        }
        if flags & wm::RI_MOUSE_WHEEL != 0 {
            self.wheel = self
                .wheel
                .saturating_add(i32::from(buttons.usButtonData as i16));
        }
    }

    fn buttons(&self, now: Instant) -> [bool; 3] {
        std::array::from_fn(|index| {
            self.buttons[index]
                || self.clicked[index]
                    .is_some_and(|then| now.saturating_duration_since(then) < CLICK_WINDOW)
        })
    }
}

fn axes(counts: [i64; 2], settings: Settings) -> [f32; 2] {
    let [x, mut y] = counts.map(|count| count as f32);
    let length = x.hypot(y);
    if length == 0.0 {
        return [0.0; 2];
    }
    if !settings.invert_y {
        y = -y;
    }
    let strength = (length / FULL_STICK_COUNTS * settings.sensitivity).min(1.0);
    let lift = STICK_DEAD_ZONE + strength * (1.0 - STICK_DEAD_ZONE);
    [x / length * lift, y / length * lift]
}

#[derive(Default)]
struct MouseLook {
    window: usize,
    capture: Option<Capture>,
    motion: Motion,
    reported: bool,
}

static LOOK: LazyLock<Mutex<MouseLook>> = LazyLock::new(|| Mutex::new(MouseLook::default()));
// Serializes native registration and clipping changes across the window and
// input polling threads. The motion lock stays free during window calls.
static TRANSITION: Mutex<()> = Mutex::new(());

fn look() -> MutexGuard<'static, MouseLook> {
    LOOK.lock().unwrap_or_else(|error| error.into_inner())
}

pub(crate) fn set_mouse_window(window: usize) {
    switch_window(window, None);
}

fn switch_window(window: usize, replacing: Option<usize>) {
    let _transition = TRANSITION.lock().unwrap_or_else(|error| error.into_inner());
    let capture = {
        let mut look = look();
        if look.window == window || replacing.is_some_and(|old| old != look.window) {
            return;
        }
        look.window = window;
        look.motion = Motion::default();
        look.capture.take()
    };
    if let Some(capture) = capture {
        capture.release();
    }
}

fn release(window: usize) {
    let _transition = TRANSITION.lock().unwrap_or_else(|error| error.into_inner());
    let capture = {
        let mut look = look();
        if look.window != window {
            return;
        }
        look.motion = Motion::default();
        look.capture.take()
    };
    if let Some(capture) = capture {
        capture.release();
        tracing::info!("mouse look released");
    }
}

fn in_foreground(window: usize) -> bool {
    // SAFETY: a plain query of the current foreground window.
    unsafe { wm::GetForegroundWindow() as usize == window }
}

fn client_rect(window: HWND) -> io::Result<RECT> {
    let mut rect = RECT::default();
    // SAFETY: this is the foreground game window and `rect` is writable.
    if unsafe { wm::GetClientRect(window, &mut rect) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut top_left = POINT {
        x: rect.left,
        y: rect.top,
    };
    let mut bottom_right = POINT {
        x: rect.right,
        y: rect.bottom,
    };
    // SAFETY: both points are writable.
    if unsafe {
        ClientToScreen(window, &mut top_left) == 0 || ClientToScreen(window, &mut bottom_right) == 0
    } {
        return Err(io::Error::last_os_error());
    }
    Ok(RECT {
        left: top_left.x,
        top: top_left.y,
        right: bottom_right.x,
        bottom: bottom_right.y,
    })
}

fn capture(window: usize) -> io::Result<()> {
    let _transition = TRANSITION.lock().unwrap_or_else(|error| error.into_inner());
    {
        let look = look();
        if look.window != window || look.capture.is_some() || !in_foreground(window) {
            return Ok(());
        }
    }
    let rect = client_rect(window as HWND)?;
    if rect.left >= rect.right || rect.top >= rect.bottom {
        return Ok(());
    }
    let previous = registered_mouse()?;
    Registration::foreground(window).install()?;
    let capture = Capture { window, previous };
    // SAFETY: a non-empty client rectangle in screen coordinates.
    if unsafe { wm::ClipCursor(&rect) } == 0 {
        let error = io::Error::last_os_error();
        capture.restore_registration();
        return Err(error);
    }
    let mut look = look();
    if look.window != window || !in_foreground(window) {
        drop(look);
        capture.release();
        return Ok(());
    }
    look.motion = Motion::default();
    look.reported = false;
    look.capture = Some(capture);
    drop(look);
    // SAFETY: null hides the cursor for the window thread. WM_SETCURSOR keeps
    // it hidden in the client area until the capture is released.
    unsafe { wm::SetCursor(null_mut()) };
    tracing::info!("mouse look captured (F2 or Escape to release)");
    Ok(())
}

fn read_mouse(lparam: isize) -> Option<(RAWMOUSE, usize)> {
    let mut raw = RAWINPUT::default();
    let mut bytes = size_of::<RAWINPUT>() as u32;
    // SAFETY: the system supplies the HRAWINPUT, and `raw` is an aligned
    // output buffer large enough for a raw mouse reading.
    let written = unsafe {
        GetRawInputData(
            lparam as _,
            RID_INPUT,
            (&raw mut raw).cast(),
            &mut bytes,
            size_of::<RAWINPUTHEADER>() as u32,
        )
    };
    if written != size_of::<RAWINPUT>() as u32 || raw.header.dwType != RIM_TYPEMOUSE {
        return None;
    }
    // SAFETY: dwType identifies the active union member.
    Some((unsafe { raw.data.mouse }, raw.header.hDevice as usize))
}

/// Handles mouse-look messages for the actual game window. Other messages
/// are left to the window's original procedure.
pub fn mouse_window_message(
    window: usize,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> Option<isize> {
    if !mouse_look_enabled()
        || !matches!(
            message,
            wm::WM_INPUT
                | wm::WM_KEYDOWN
                | wm::WM_KEYUP
                | wm::WM_SETCURSOR
                | wm::WM_KILLFOCUS
                | wm::WM_ACTIVATE
                | wm::WM_ACTIVATEAPP
                | wm::WM_CANCELMODE
                | wm::WM_ENTERSIZEMOVE
                | wm::WM_SIZE
                | wm::WM_CLOSE
                | wm::WM_NCDESTROY
                | wm::WM_SYSCOMMAND
        )
    {
        return None;
    }
    let captured = {
        let look = look();
        if look.window != window {
            return None;
        }
        look.capture.is_some()
    };
    match message {
        wm::WM_KEYDOWN if wparam == usize::from(VK_F2) => {
            if lparam & (1 << 30) == 0 {
                if captured {
                    release(window);
                } else if let Err(error) = capture(window) {
                    tracing::warn!(%error, "could not capture mouse look");
                }
            }
            Some(0)
        }
        wm::WM_KEYUP if wparam == usize::from(VK_F2) => Some(0),
        wm::WM_SETCURSOR if captured && lparam as u16 == wm::HTCLIENT as u16 => {
            // SAFETY: null means do not draw a cursor in the client area.
            unsafe { wm::SetCursor(null_mut()) };
            Some(1)
        }
        wm::WM_INPUT if captured => {
            let (mouse, device) = read_mouse(lparam)?;
            if in_foreground(window) {
                let mut look = look();
                if look.window == window && look.capture.is_some() {
                    let now = Instant::now();
                    let delta = look.motion.delta(mouse, device);
                    look.motion.record(now, delta);
                    look.motion.record_buttons(now, mouse);
                }
            }
            // SAFETY: Windows requires default processing to clean up this
            // foreground raw-input message after its data is read.
            unsafe { wm::DefWindowProcW(window as HWND, message, wparam, lparam) };
            Some(0)
        }
        wm::WM_NCDESTROY => {
            switch_window(0, Some(window));
            None
        }
        wm::WM_KILLFOCUS
        | wm::WM_CANCELMODE
        | wm::WM_ENTERSIZEMOVE
        | wm::WM_SIZE
        | wm::WM_CLOSE => {
            release(window);
            None
        }
        wm::WM_ACTIVATE if wparam as u16 == wm::WA_INACTIVE as u16 => {
            release(window);
            None
        }
        wm::WM_ACTIVATEAPP if wparam == 0 => {
            release(window);
            None
        }
        wm::WM_KEYDOWN if wparam == usize::from(VK_ESCAPE) => {
            release(window);
            None
        }
        wm::WM_KEYDOWN if wparam == usize::from(b'P') && super::gta5_keys_enabled() => {
            release(window);
            None
        }
        wm::WM_SYSCOMMAND if wparam & 0xfff0 == wm::SC_CLOSE as usize => {
            release(window);
            None
        }
        _ => None,
    }
}

#[derive(Default)]
pub struct MouseInput {
    pub captured: bool,
    pub stick: [f32; 2],
    /// Left, right and middle.
    pub buttons: [bool; 3],
    /// Signed wheel movement in Win32 wheel units.
    pub wheel: i32,
}

/// The latest position-independent reading from the captured mouse.
pub fn mouse_input() -> MouseInput {
    if !SETTINGS.enabled {
        return MouseInput::default();
    }
    let mut look = look();
    if look.capture.is_none() {
        return MouseInput::default();
    }
    if !in_foreground(look.window) {
        let window = look.window;
        drop(look);
        release(window);
        return MouseInput::default();
    }
    let now = Instant::now();
    let counts = look.motion.totals(now);
    let mut settings = *SETTINGS;
    settings.sensitivity *= f32::from_bits(PROFILE_MOUSE_SCALE.load(Ordering::Relaxed));
    let stick = axes(counts, settings);
    if !look.reported && counts != [0; 2] {
        look.reported = true;
        tracing::debug!(?stick, "mouse look sent a right-stick reading");
    }
    MouseInput {
        captured: true,
        stick,
        buttons: look.motion.buttons(now),
        wheel: std::mem::take(&mut look.motion.wheel),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mouse_motion_ages_out_and_opposing_motion_cancels() {
        let start = Instant::now();
        let mut motion = Motion::default();
        motion.record(start, [70, -18]);
        assert_eq!(motion.totals(start), [70, -18]);
        let later = start + Duration::from_millis(20);
        motion.record(later, [-70, 18]);
        assert_eq!(motion.totals(later), [0; 2]);
        assert_eq!(motion.totals(start + MOTION_WINDOW), [-70, 18]);
        assert_eq!(motion.totals(later + MOTION_WINDOW), [0; 2]);
    }

    #[test]
    fn mouse_axes_match_console_axes_and_limit_diagonals() {
        let mut settings = Settings {
            enabled: true,
            sensitivity: 1.0,
            invert_y: false,
        };
        assert_eq!(axes([0, 0], settings), [0.0; 2]);
        let [x, y] = axes([20, -10], settings);
        assert!(x > y && y > 0.0);
        assert!(axes([1, 0], settings)[0] > STICK_DEAD_ZONE);
        let [x, y] = axes([500, 500], settings);
        assert!(x > 0.0 && y < 0.0 && (x.hypot(y) - 1.0).abs() < 1e-6);
        settings.invert_y = true;
        assert!(axes([0, -25], settings)[1] < 0.0);
    }

    #[test]
    fn buttons_and_wheel_are_read_without_mouse_motion() {
        let start = Instant::now();
        let mut motion = Motion::default();
        let mut mouse = RAWMOUSE::default();
        mouse.Anonymous.Anonymous.usButtonFlags =
            (wm::RI_MOUSE_LEFT_BUTTON_DOWN | wm::RI_MOUSE_WHEEL) as u16;
        mouse.Anonymous.Anonymous.usButtonData = -120i16 as u16;
        motion.record_buttons(start, mouse);
        assert_eq!(motion.wheel, -120);
        assert_eq!(motion.buttons(start + CLICK_WINDOW), [true, false, false]);
        mouse.Anonymous.Anonymous.usButtonFlags = wm::RI_MOUSE_LEFT_BUTTON_UP as u16;
        motion.record_buttons(start, mouse);
        assert_eq!(motion.buttons(start), [true, false, false]);
        assert_eq!(motion.buttons(start + CLICK_WINDOW), [false; 3]);
    }
}
