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
