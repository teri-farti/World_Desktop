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
pub struct WindowSink {
    hwnd: usize,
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
            pid,
            x: 0,
            y: 0,
            buttons: 0,
        })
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
        matches!(target,Target::Window(w)|Target::Game(w) if *w==self.hwnd as u64)
            && self.valid()
            && desktop_available()
            && unsafe { GetForegroundWindow() as usize == self.hwnd }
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
            _ => Err(Error::Unsupported),
        }
    }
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
