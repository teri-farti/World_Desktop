use super::*;
use vigem_client::{Client, TargetId, XGamepad, Xbox360Wired};
use windows_sys::Win32::UI::{Controls::*, Input::Pointer::*, WindowsAndMessaging::*};
#[derive(Default)]
pub struct ViGEmBus([Option<Xbox360Wired<Client>>; 4]);
impl GamepadBackend for ViGEmBus {
    fn attach(&mut self, s: Slot) -> Result<(), Error> {
        let entry = &mut self.0[s as usize];
        if entry.is_some() {
            return Err(Error::Occupied);
        }
        let mut pad = Xbox360Wired::new(
            Client::connect().map_err(|_| Error::Disconnected)?,
            TargetId::XBOX360_WIRED,
        );
        pad.plugin()
            .and_then(|_| pad.wait_ready())
            .map_err(|_| Error::Disconnected)?;
        *entry = Some(pad);
        Ok(())
    }
    fn report(&mut self, s: Slot, state: &GamepadState) -> Result<(), Error> {
        if state.motion != [0.; 3] {
            return Err(Error::Unsupported);
        }
        let [thumb_lx, thumb_ly, thumb_rx, thumb_ry, l, r] = state.axes;
        self.0[s as usize]
            .as_mut()
            .ok_or(Error::Disconnected)?
            .update(&XGamepad {
                buttons: (state.buttons as u16).into(),
                left_trigger: (l.max(0) >> 7) as u8,
                right_trigger: (r.max(0) >> 7) as u8,
                thumb_lx,
                thumb_ly,
                thumb_rx,
                thumb_ry,
            })
            .map_err(|_| Error::Disconnected)
    }
    fn detach(&mut self, s: Slot) -> Result<(), Error> {
        self.0[s as usize]
            .take()
            .ok_or(Error::Disconnected)?
            .unplug()
            .map_err(|_| Error::Disconnected)
    }
}
/// Only for owner-approved extended desktop mode. Do not route isolated seats here.
pub struct Digitizer {
    device: HSYNTHETICPOINTERDEVICE,
    down: bool,
}
impl Digitizer {
    pub fn open() -> std::io::Result<Self> {
        let device = unsafe { CreateSyntheticPointerDevice(PT_PEN, 1, POINTER_FEEDBACK_NONE) };
        if device.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        Ok(Self {
            device,
            down: false,
        })
    }
    pub fn write(&mut self, p: &Pen, rect: [i32; 4]) -> Result<(), Error> {
        let [x, y, w, h] = rect;
        if !p.valid() || w <= 0 || h <= 0 {
            return Err(Error::Denied);
        }
        let mut pen = POINTER_PEN_INFO::default();
        let i = &mut pen.pointerInfo;
        i.pointerType = PT_PEN;
        i.pointerId = 1;
        i.ptPixelLocation.x = x.saturating_add((p.x * (w - 1) as f32) as i32);
        i.ptPixelLocation.y = y.saturating_add((p.y * (h - 1) as f32) as i32);
        i.pointerFlags = POINTER_FLAG_INRANGE
            | match (self.down, p.hover) {
                (true, true) => POINTER_FLAG_UP,
                (false, true) => POINTER_FLAG_UPDATE,
                (false, false) => POINTER_FLAG_DOWN | POINTER_FLAG_INCONTACT,
                (true, false) => POINTER_FLAG_UPDATE | POINTER_FLAG_INCONTACT,
            };
        pen.penMask = PEN_MASK_PRESSURE | PEN_MASK_TILT_X | PEN_MASK_TILT_Y;
        pen.penFlags = if p.eraser {
            PEN_FLAG_ERASER | PEN_FLAG_INVERTED
        } else {
            0
        } | if p.barrel { PEN_FLAG_BARREL } else { 0 };
        pen.pressure = if p.hover {
            0
        } else {
            (1024. * p.pressure) as u32
        };
        pen.tiltX = p.tilt[0] as i32;
        pen.tiltY = p.tilt[1] as i32;
        let info = POINTER_TYPE_INFO {
            r#type: PT_PEN,
            Anonymous: POINTER_TYPE_INFO_0 { penInfo: pen },
        };
        if unsafe { InjectSyntheticPointerInput(self.device, &info, 1) } == 0 {
            return Err(Error::Denied);
        }
        self.down = !p.hover;
        Ok(())
    }
}
impl Drop for Digitizer {
    fn drop(&mut self) {
        unsafe { DestroySyntheticPointerDevice(self.device) }
    }
}
/// Bound exclusively to an authenticated owner's selected display. Windows
/// still enforces UIPI. Never switch desktops or elevate to inject input.
pub struct DesktopSink {
    monitor: usize,
    // The logical display ID is not a Windows HMONITOR.
    display: Option<u64>,
    buttons: u8,
}

fn desktop_axis(value: u16, start: i32, span: i32, origin: i32, total: i32) -> Result<i32, Error> {
    if span <= 0 || total <= 0 {
        return Err(Error::Disconnected);
    }
    let pixel = i64::from(start) - i64::from(origin)
        + (i64::from(value) * i64::from(span - 1) + 32767) / 65535;
    if !(0..i64::from(total)).contains(&pixel) {
        return Err(Error::Disconnected);
    }
    Ok(((pixel * 65536 + 32768) / i64::from(total)).min(65535) as i32)
}

fn cursor_position([left, top, width, height]: [i32; 4], x: i32, y: i32) -> Option<(f32, f32)> {
    let axis = |v: i32, origin: i32, span: i32| {
        let d = v.checked_sub(origin)?;
        (0..span)
            .contains(&d)
            .then(|| d as f32 / (span - 1).max(1) as f32)
    };
    Some((axis(x, left, width)?, axis(y, top, height)?))
}

impl DesktopSink {
    /// Return a normalized pointer only inside the shared monitor.
    pub fn cursor(handle: u64) -> Option<(f32, f32)> {
        let bounds = monitor_rect(handle as usize).ok()?;
        let mut info = CURSORINFO {
            cbSize: std::mem::size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetCursorInfo(&mut info) } == 0 || info.flags != CURSOR_SHOWING {
            return None;
        }
        cursor_position(bounds, info.ptScreenPos.x, info.ptScreenPos.y)
    }

    pub fn open(handle: u64) -> Result<Self, Error> {
        monitor_rect(handle as usize)?;
        Ok(Self {
            monitor: handle as usize,
            display: None,
            buttons: 0,
        })
    }

    pub fn virtual_display(display: u64, handle: u64) -> Result<Self, Error> {
        let mut sink = Self::open(handle)?;
        sink.display = Some(display);
        Ok(sink)
    }

    fn owns_foreground(&self) -> bool {
        use windows_sys::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONULL};
        unsafe {
            let hwnd = GetForegroundWindow();
            !hwnd.is_null()
                && IsIconic(hwnd) == 0
                && MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL) as usize == self.monitor
        }
    }

    fn matches_target(&self, target: &Target) -> bool {
        match (self.display, target) {
            (Some(display), Target::VirtualDisplay(id)) => display == *id,
            (None, Target::Physical(id)) => self.monitor == *id as usize,
            _ => false,
        }
    }

    fn mouse(&mut self, pos: Option<(u16, u16)>, buttons: u8, wheel: i16) -> Result<(), Error> {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
        let mut m = MOUSEINPUT::default();
        if let Some((x, y)) = pos {
            let [left, top, w, h] = monitor_rect(self.monitor)?;
            let metric = |n| unsafe { GetSystemMetrics(n) };
            m.dx = desktop_axis(
                x,
                left,
                w,
                metric(SM_XVIRTUALSCREEN),
                metric(SM_CXVIRTUALSCREEN),
            )?;
            m.dy = desktop_axis(
                y,
                top,
                h,
                metric(SM_YVIRTUALSCREEN),
                metric(SM_CYVIRTUALSCREEN),
            )?;
            m.dwFlags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
        }
        for (mask, down, up) in [
            (1, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
            (2, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
            (4, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
        ] {
            if (self.buttons ^ buttons) & mask != 0 {
                m.dwFlags |= if buttons & mask != 0 { down } else { up };
            }
        }
        if wheel != 0 {
            m.dwFlags |= MOUSEEVENTF_WHEEL;
            m.mouseData = wheel as u32;
        }
        if m.dwFlags != 0 {
            desktop_send(&[INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 { mi: m },
            }])?;
        }
        // X buttons and wheel events use the same mouseData field.
        for (mask, data) in [(8, 1), (16, 2)] {
            if (self.buttons ^ buttons) & mask != 0 {
                desktop_send(&[INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            mouseData: data,
                            dwFlags: if buttons & mask != 0 {
                                MOUSEEVENTF_XDOWN
                            } else {
                                MOUSEEVENTF_XUP
                            },
                            ..Default::default()
                        },
                    },
                }])?;
            }
        }
        self.buttons = buttons;
        Ok(())
    }
}

fn desktop_send(
    events: &[windows_sys::Win32::UI::Input::KeyboardAndMouse::INPUT],
) -> Result<(), Error> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
    if !desktop_available() || events.is_empty() {
        return Err(Error::Denied);
    }
    let sent = unsafe {
        SendInput(
            events.len() as u32,
            events.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        )
    };
    if sent as usize != events.len() {
        return Err(Error::Denied);
    }
    Ok(())
}

impl SeatSink for DesktopSink {
    fn focused(&self, target: &Target) -> bool {
        self.matches_target(target) && monitor_rect(self.monitor).is_ok() && desktop_available()
    }
    fn emit(&mut self, event: Input) -> Result<(), Error> {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
        // A click can activate a window on the new monitor. Until then,
        // do not type into the local user's active app on another screen.
        // Releases must still get through so a focus change cannot stick keys.
        if self.display.is_some() {
            match &event {
                Input::Key { down: true, .. } | Input::DesktopText(_)
                    if !self.owns_foreground() =>
                {
                    return Err(Error::Denied)
                }
                Input::Wheel(_) if Self::cursor(self.monitor as u64).is_none() => {
                    return Err(Error::Denied)
                }
                _ => {}
            }
        }
        let key = |scan, flags| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wScan: scan,
                    dwFlags: flags,
                    ..Default::default()
                },
            },
        };
        match event {
            Input::Key { scan: 0x145, down } => desktop_send(&[INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VK_PAUSE,
                        dwFlags: if down { 0 } else { KEYEVENTF_KEYUP },
                        ..Default::default()
                    },
                },
            }]),
            Input::Key { scan, down } => {
                let mut flags = KEYEVENTF_SCANCODE;
                if scan > 255 {
                    flags |= KEYEVENTF_EXTENDEDKEY;
                }
                if !down {
                    flags |= KEYEVENTF_KEYUP;
                }
                desktop_send(&[key(scan & 255, flags)])
            }
            Input::DesktopText(text) => {
                let events: Vec<_> = text
                    .encode_utf16()
                    .flat_map(|ch| {
                        [
                            key(ch, KEYEVENTF_UNICODE),
                            key(ch, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP),
                        ]
                    })
                    .collect();
                desktop_send(&events)
            }
            Input::DesktopPointer { x, y, buttons } => self.mouse(Some((x, y)), buttons, 0),
            Input::Wheel(delta) => self.mouse(None, self.buttons, delta),
            Input::Mouse { dx, dy, buttons } => {
                if dx == 0 && dy == 0 && buttons == 0 {
                    return self.mouse(None, 0, 0);
                }
                let mut point = windows_sys::Win32::Foundation::POINT::default();
                if unsafe { GetCursorPos(&mut point) } == 0 {
                    return Err(Error::Disconnected);
                }
                let [left, top, w, h] = monitor_rect(self.monitor)?;
                let offset = |pixel: i32, delta: i32, origin: i32, span: i32| {
                    let last = i64::from(span - 1).max(1);
                    let pos = i64::from(pixel) + i64::from(delta) - i64::from(origin);
                    ((pos.clamp(0, last) * 65535 + last / 2) / last) as u16
                };
                self.mouse(
                    Some((offset(point.x, dx, left, w), offset(point.y, dy, top, h))),
                    buttons,
                    0,
                )
            }
            _ => Err(Error::Unsupported),
        }
    }
}

#[test]
fn virtual_input_is_bound_to_the_logical_display_only() {
    let sink = DesktopSink {
        monitor: 45,
        display: Some(12),
        buttons: 0,
    };
    assert!(sink.matches_target(&Target::VirtualDisplay(12)));
    assert!(!sink.matches_target(&Target::VirtualDisplay(45)));
    assert!(!sink.matches_target(&Target::Physical(45)));
    let rect = [-1920, -200, 1920, 1080];
    assert_eq!(cursor_position(rect, -1920, -200), Some((0., 0.)));
    assert_eq!(cursor_position(rect, -1, 879), Some((1., 1.)));
    assert_eq!(cursor_position(rect, 0, 0), None);
    assert_eq!(cursor_position(rect, -5, 880), None);
    for (x, y) in [(-1920, -200), (-1578, 705), (-1, 879)] {
        let (u, v) = cursor_position(rect, x, y).unwrap();
        let dx = desktop_axis((u * 65535.).round() as u16, -1920, 1920, -1920, 3840).unwrap();
        let dy = desktop_axis((v * 65535.).round() as u16, -200, 1080, -200, 1280).unwrap();
        assert_eq!((dx * 3840 / 65536 - 1920, dy * 1280 / 65536 - 200), (x, y));
    }
}

#[test]
fn desktop_coordinates_include_negative_monitor_origins() {
    assert_eq!(desktop_axis(0, -1920, 1920, -1920, 3840).unwrap(), 8);
    assert!(desktop_axis(65535, -1920, 1920, -1920, 3840).unwrap() < 32768);
    assert!(desktop_axis(0, 0, 1920, -1920, 3840).unwrap() >= 32768);
    assert!(desktop_axis(0, 0, 0, 0, 0).is_err());
}

pub struct WindowSink {
    hwnd: usize,
    station: Option<u64>,
    pid: u32,
    x: i32,
    y: i32,
    buttons: u8,
}
impl WindowSink {
    pub fn open(handle: u64) -> Result<Self, Error> {
        let mut pid = 0;
        let hwnd = handle as usize;
        if hwnd == 0 || unsafe { GetWindowThreadProcessId(hwnd as _, &mut pid) } == 0 {
            return Err(Error::Denied);
        }
        Ok(Self {
            hwnd,
            station: None,
            pid,
            x: 0,
            y: 0,
            buttons: 0,
        })
    }
    pub fn bind_station(&mut self, monitor: u64, pid: u32) -> Result<(), Error> {
        if monitor == 0 || self.pid != pid || !self.valid() {
            return Err(Error::Denied);
        }
        self.station = Some(monitor);
        Ok(())
    }
    fn valid(&self) -> bool {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(self.hwnd as _, &mut pid) != 0 && pid == self.pid }
    }
    fn post(&self, msg: u32, param: usize, data: isize) -> Result<(), Error> {
        if self.valid() && unsafe { PostMessageW(self.hwnd as _, msg, param, data) } != 0 {
            Ok(())
        } else {
            Err(Error::Disconnected)
        }
    }
    pub fn title(&self) -> Result<String, Error> {
        if !self.valid() {
            return Err(Error::Denied);
        }
        let mut s = [0u16; 512];
        let n = unsafe { GetWindowTextW(self.hwnd as _, s.as_mut_ptr(), 512) };
        Ok(String::from_utf16_lossy(&s[..n as usize]))
    }
}
impl SeatSink for WindowSink {
    fn focused(&self, target: &Target) -> bool {
        use windows_sys::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONULL};
        matches!(target,Target::Window(w)|Target::Game(w) if *w==self.hwnd as u64)
            && self.valid()
            && desktop_available()
            && unsafe {
                match self.station {
                    Some(m) => {
                        IsIconic(self.hwnd as _) == 0
                            && IsWindowVisible(self.hwnd as _) != 0
                            && MonitorFromWindow(self.hwnd as _, MONITOR_DEFAULTTONULL) as u64 == m
                    }
                    None => GetForegroundWindow() as usize == self.hwnd,
                }
            }
    }
    fn emit(&mut self, event: Input) -> Result<(), Error> {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
        match event {
            Input::Key { scan, down } => {
                let code = if scan > 255 {
                    0xe000 | scan & 255
                } else {
                    scan
                };
                let vk = unsafe { MapVirtualKeyW(code as u32, MAPVK_VSC_TO_VK_EX) };
                if vk == 0 {
                    return Err(Error::Denied);
                }
                let lp = 1 | ((scan as u32) << 16) | if down { 0 } else { 0xc0000000 };
                self.post(
                    if down { WM_KEYDOWN } else { WM_KEYUP },
                    vk as usize,
                    lp as isize,
                )
            }
            Input::DesktopText(text) => {
                for code in text.encode_utf16() {
                    self.post(WM_CHAR, code as usize, 1)?;
                }
                Ok(())
            }
            Input::DesktopPointer { x, y, buttons } => {
                let mut r = windows_sys::Win32::Foundation::RECT::default();
                if unsafe { GetClientRect(self.hwnd as _, &mut r) } == 0 {
                    return Err(Error::Disconnected);
                }
                self.x = window_axis(x, r.right);
                self.y = window_axis(y, r.bottom);
                self.emit(Input::Mouse {
                    dx: 0,
                    dy: 0,
                    buttons,
                })
            }
            Input::Mouse { dx, dy, buttons } => {
                let mut r = windows_sys::Win32::Foundation::RECT::default();
                if unsafe { GetClientRect(self.hwnd as _, &mut r) } == 0 {
                    return Err(Error::Disconnected);
                }
                self.x = self.x.saturating_add(dx).clamp(0, (r.right - 1).max(0));
                self.y = self.y.saturating_add(dy).clamp(0, (r.bottom - 1).max(0));
                let point = (self.x | (self.y << 16)) as isize;
                let flags = (buttons & 3 | ((buttons & 4) << 2)) as usize;
                self.post(WM_MOUSEMOVE, flags, point)?;
                for (mask, down, up) in [
                    (1, WM_LBUTTONDOWN, WM_LBUTTONUP),
                    (2, WM_RBUTTONDOWN, WM_RBUTTONUP),
                    (4, WM_MBUTTONDOWN, WM_MBUTTONUP),
                ] {
                    if (self.buttons ^ buttons) & mask != 0 {
                        self.post(if buttons & mask != 0 { down } else { up }, flags, point)?;
                    }
                }
                self.buttons = buttons;
                Ok(())
            }
            Input::Wheel(delta) => {
                use windows_sys::Win32::{Foundation::POINT, Graphics::Gdi::ClientToScreen};
                let mut p = POINT {
                    x: self.x,
                    y: self.y,
                };
                if unsafe { ClientToScreen(self.hwnd as _, &mut p) } == 0 {
                    return Err(Error::Disconnected);
                }
                let flags = (self.buttons & 3 | ((self.buttons & 4) << 2)) as usize;
                self.post(
                    WM_MOUSEWHEEL,
                    flags | ((delta as u16 as usize) << 16),
                    ((p.x & 0xffff) | (p.y << 16)) as isize,
                )
            }
            _ => Err(Error::Unsupported),
        }
    }
}
fn window_axis(position: u16, size: i32) -> i32 {
    ((i64::from(position) * i64::from(size.saturating_sub(1).max(0)) + 32767) / 65535) as i32
}

#[test]
fn station_touch_stays_in_client_rect() {
    assert_eq!(window_axis(0, 1920), 0);
    assert_eq!(window_axis(32768, 1280), 640);
    assert_eq!(window_axis(65535, 1080), 1079);
    assert_eq!(window_axis(65535, 0), 0);
}

/// A pen is bound to the exact extended monitor selected by the local owner.
/// Creating and destroying the native device on its worker avoids moving a
/// synthetic pointer handle between the host watchdog and network threads.
pub struct TabletSink {
    display: u64,
    monitor: usize,
    // Keep key releases paired with the original recipient across focus changes.
    shortcuts: Option<(WindowSink, std::collections::HashSet<u16>)>,
    worker: std::sync::mpsc::SyncSender<PenRequest>,
}
type PenRequest = (Option<Pen>, std::sync::mpsc::Sender<Result<(), Error>>);
fn desktop_available() -> bool {
    use windows_sys::Win32::System::StationsAndDesktops::*;
    unsafe {
        let d = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
        if d.is_null() {
            return false;
        }
        let mut name = [0u16; 64];
        let mut len = 0;
        let ok = GetUserObjectInformationW(d, UOI_NAME, name.as_mut_ptr().cast(), 128, &mut len);
        CloseDesktop(d);
        ok != 0
            && String::from_utf16_lossy(&name[..name.iter().position(|&n| n == 0).unwrap_or(64)])
                .eq_ignore_ascii_case("Default")
    }
}
fn monitor_rect(h: usize) -> Result<[i32; 4], Error> {
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFO};
    let mut m = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(h as _, &mut m) } == 0 {
        return Err(Error::Disconnected);
    }
    let r = m.rcMonitor;
    Ok([r.left, r.top, r.right - r.left, r.bottom - r.top])
}
impl TabletSink {
    pub fn new(display: u64, monitor: u64) -> Result<Self, Error> {
        let monitor = monitor as usize;
        monitor_rect(monitor)?;
        let (tx, rx) = std::sync::mpsc::sync_channel::<PenRequest>(1);
        std::thread::spawn(move || {
            let mut device = None;
            while let Ok((event, done)) = rx.recv() {
                let status = if let Some(pen) = event {
                    (|| {
                        if !desktop_available() {
                            return Err(Error::Denied);
                        }
                        let rect = monitor_rect(monitor)?;
                        if device.is_none() {
                            device = Some(Digitizer::open().map_err(|_| Error::Disconnected)?)
                        }
                        device
                            .as_mut()
                            .ok_or(Error::Disconnected)?
                            .write(&pen, rect)
                    })()
                } else {
                    device = None;
                    Ok(())
                };
                if done.send(status).is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            display,
            monitor,
            shortcuts: None,
            worker: tx,
        })
    }

    fn shortcut(&mut self, scan: u16, down: bool) -> Result<(), Error> {
        // Tablet sessions support only the drawing toolbar. These messages
        // are local to the selected window and never use global SendInput.
        if !matches!(scan, 26 | 27 | 29 | 42 | 44 | 57) {
            return Err(Error::Denied);
        }
        let event = Input::Key { scan, down };
        if !down {
            let (sink, held) = self.shortcuts.as_mut().ok_or(Error::Denied)?;
            if !held.remove(&scan) {
                return Err(Error::Denied);
            }
            let result = sink.emit(event);
            if held.is_empty() {
                self.shortcuts = None;
            }
            return result;
        }
        let hwnd = unsafe { GetForegroundWindow() };
        let window = WindowSink::open(hwnd as u64)?;
        let [x, y, w, h] = monitor_rect(self.monitor)?;
        let mut r = windows_sys::Win32::Foundation::RECT::default();
        let mut origin = windows_sys::Win32::Foundation::POINT::default();
        if unsafe { GetClientRect(hwnd, &mut r) } == 0
            || unsafe { windows_sys::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut origin) } == 0
            || r.right <= 0
            || r.bottom <= 0
            || origin.x < x
            || origin.y < y
            || origin.x.saturating_add(r.right) > x.saturating_add(w)
            || origin.y.saturating_add(r.bottom) > y.saturating_add(h)
            || !window.focused(&Target::Window(hwnd as u64))
        {
            return Err(Error::Denied);
        }
        if let Some((sink, held)) = self.shortcuts.as_mut() {
            if sink.hwnd != hwnd as usize || (scan == 44 && !held.contains(&29)) {
                return Err(Error::Denied);
            }
            sink.emit(event)?;
            held.insert(scan);
        } else {
            if scan == 44 {
                return Err(Error::Denied);
            }
            let mut first = window;
            first.emit(event)?;
            self.shortcuts = Some((first, [scan].into()));
        }
        Ok(())
    }
}
impl SeatSink for TabletSink {
    fn focused(&self, t: &Target) -> bool {
        *t == Target::VirtualDisplay(self.display)
            && monitor_rect(self.monitor).is_ok()
            && desktop_available()
    }
    fn emit(&mut self, e: Input) -> Result<(), Error> {
        let p = match e {
            Input::Key { scan, down } => return self.shortcut(scan, down),
            Input::Stylus(p) => Some(p),
            Input::Pen {
                x,
                y,
                pressure,
                tilt,
                hover,
            } => Some(Pen {
                x,
                y,
                pressure,
                tilt,
                hover,
                eraser: false,
                barrel: false,
            }),
            Input::Mouse {
                dx: 0,
                dy: 0,
                buttons: 0,
            } => None,
            _ => return Err(Error::Denied),
        };
        let (done, result) = std::sync::mpsc::channel();
        self.worker
            .try_send((p, done))
            .map_err(|_| Error::Disconnected)?;
        result
            .recv_timeout(std::time::Duration::from_secs(1))
            .map_err(|_| Error::Disconnected)?
    }
}
