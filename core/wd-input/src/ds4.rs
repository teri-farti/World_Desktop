//! Optional ViGEmClient extended DS4 report ABI. The host supplies an
//! absolute path to its trusted DLL. No driver is installed or downloaded.
use super::*;
use libloading::Library;
use std::{path::Path, time::Instant};

#[repr(C)]
struct Report([u8; 63]);
fn report(state: &GamepadState, stamp: u16) -> Report {
    let mut r = [0; 63];
    for (i, &axis) in state.axes[..4].iter().enumerate() {
        let value = if i % 2 == 1 {
            axis.saturating_neg()
        } else {
            axis
        };
        r[i] = ((i32::from(value) + 32768) >> 8) as u8;
    }
    // XInput dpad and button masks to DS4 hat and buttons.
    let bits = state.buttons;
    let mut buttons: u16 = match bits & 15 {
        1 => 0,
        9 => 1,
        8 => 2,
        10 => 3,
        2 => 4,
        6 => 5,
        4 => 6,
        5 => 7,
        _ => 8,
    };
    for (mask, bit) in [
        (0x4000, 4),
        (0x1000, 5),
        (0x2000, 6),
        (0x8000, 7),
        (0x100, 8),
        (0x200, 9),
        (0x20, 12),
        (0x10, 13),
        (0x40, 14),
        (0x80, 15),
    ] {
        if bits & mask != 0 {
            buttons |= 1 << bit
        }
    }
    for i in 0..2 {
        r[7 + i] = (state.axes[4 + i].max(0) >> 7) as u8;
        if r[7 + i] > 0 {
            buttons |= 1 << (10 + i)
        }
    }
    r[4..6].copy_from_slice(&buttons.to_le_bytes());
    r[6] = ((bits >> 10) & 1) as u8;
    r[9..11].copy_from_slice(&stamp.to_le_bytes());
    r[11] = 255;
    r[29] = 0x1b;
    for (i, rate) in state.motion.iter().enumerate() {
        let val = (rate.to_degrees() * 16.0).round() as i16;
        r[12 + 2 * i..14 + 2 * i].copy_from_slice(&val.to_le_bytes())
    }
    Report(r)
}
/// Only access the owner-configured DLL when a player requests a slot.
pub struct ConfiguredDualShock {
    path: std::path::PathBuf,
    device: Option<DualShock>,
}
impl ConfiguredDualShock {
    /// # Safety
    /// The path must refer to a trusted ViGEmClient binary on every attach.
    pub unsafe fn new(path: std::path::PathBuf) -> Self {
        Self { path, device: None }
    }
}
impl GamepadBackend for ConfiguredDualShock {
    fn attach(&mut self, slot: Slot) -> Result<(), Error> {
        if self.device.is_none() {
            self.device = Some(unsafe { DualShock::open(&self.path) }?);
        }
        self.device
            .as_mut()
            .ok_or(Error::Disconnected)?
            .attach(slot)
    }
    fn report(&mut self, slot: Slot, state: &GamepadState) -> Result<(), Error> {
        self.device
            .as_mut()
            .ok_or(Error::Disconnected)?
            .report(slot, state)
    }
    fn detach(&mut self, slot: Slot) -> Result<(), Error> {
        self.device
            .as_mut()
            .ok_or(Error::Disconnected)?
            .detach(slot)
    }
}

#[test]
fn missing_driver_does_not_reserve_slot() {
    let path = std::env::temp_dir()
        .join(format!("wd-absent-{}", std::process::id()))
        .join("ViGEmClient.dll");
    assert!(!path.exists());
    let backend: Box<dyn GamepadBackend> = Box::new(unsafe { ConfiguredDualShock::new(path) });
    let mut couch = Couch::new(backend);
    let id = DeviceId([3; 32]);
    assert_eq!(couch.auto(id), Err(Error::Disconnected));
    assert_eq!(couch.slot(id), None);
}

type Alloc = unsafe extern "C" fn() -> usize;
type Free = unsafe extern "C" fn(usize);
type Connect = unsafe extern "C" fn(usize) -> u32;
type TargetOp = unsafe extern "C" fn(usize, usize) -> u32;
type Update = unsafe extern "C" fn(usize, usize, Report) -> u32;
const OK: u32 = 0x20000000;
pub struct DualShock {
    client: usize,
    pads: [usize; 4],
    start: Instant,
    disconnect: Free,
    free: Free,
    alloc_pad: Alloc,
    free_pad: Free,
    add: TargetOp,
    remove: TargetOp,
    update: Update,
    _dll: Library,
}
impl DualShock {
    /// # Safety
    /// The caller must trust this native binary and its ViGEmClient C ABI.
    pub unsafe fn open(path: &Path) -> Result<Self, Error> {
        if !path.is_absolute() {
            return Err(Error::Denied);
        }
        let dll = unsafe { Library::new(path) }.map_err(|_| Error::Disconnected)?;
        macro_rules! symbol {
            ($name:literal,$ty:ty) => {
                *unsafe { dll.get::<$ty>(concat!($name, "\0").as_bytes()) }
                    .map_err(|_| Error::Unsupported)?
            };
        }
        let alloc = symbol!("vigem_alloc", Alloc);
        let free = symbol!("vigem_free", Free);
        let connect = symbol!("vigem_connect", Connect);
        let disconnect = symbol!("vigem_disconnect", Free);
        let alloc_pad = symbol!("vigem_target_ds4_alloc", Alloc);
        let free_pad = symbol!("vigem_target_free", Free);
        let add = symbol!("vigem_target_add", TargetOp);
        let remove = symbol!("vigem_target_remove", TargetOp);
        let update = symbol!("vigem_target_ds4_update_ex", Update);
        let client = unsafe { alloc() };
        if client == 0 {
            return Err(Error::Disconnected);
        }
        if unsafe { connect(client) } != OK {
            unsafe { free(client) };
            return Err(Error::Disconnected);
        }
        Ok(Self {
            client,
            pads: [0; 4],
            start: Instant::now(),
            disconnect,
            free,
            alloc_pad,
            free_pad,
            add,
            remove,
            update,
            _dll: dll,
        })
    }
}
impl GamepadBackend for DualShock {
    fn attach(&mut self, slot: Slot) -> Result<(), Error> {
        let target = &mut self.pads[slot as usize];
        if *target != 0 {
            return Err(Error::Occupied);
        }
        let ptr = unsafe { (self.alloc_pad)() };
        if ptr == 0 {
            return Err(Error::Disconnected);
        }
        if unsafe { (self.add)(self.client, ptr) } != OK {
            unsafe { (self.free_pad)(ptr) };
            return Err(Error::Disconnected);
        }
        *target = ptr;
        Ok(())
    }
    fn report(&mut self, slot: Slot, state: &GamepadState) -> Result<(), Error> {
        let ptr = self.pads[slot as usize];
        if ptr == 0 {
            return Err(Error::Disconnected);
        }
        let data = report(state, (self.start.elapsed().as_micros() * 3 / 16) as u16);
        if unsafe { (self.update)(self.client, ptr, data) } != OK {
            return Err(Error::Disconnected);
        }
        Ok(())
    }
    fn detach(&mut self, slot: Slot) -> Result<(), Error> {
        let ptr = std::mem::take(&mut self.pads[slot as usize]);
        if ptr == 0 {
            return Err(Error::Disconnected);
        }
        let result = unsafe { (self.remove)(self.client, ptr) };
        unsafe { (self.free_pad)(ptr) };
        if result != OK {
            return Err(Error::Disconnected);
        }
        Ok(())
    }
}
impl Drop for DualShock {
    fn drop(&mut self) {
        for slot in SLOTS {
            let _ = self.detach(slot);
        }
        unsafe {
            (self.disconnect)(self.client);
            (self.free)(self.client)
        }
    }
}
#[test]
fn extended_report_has_neutral_hat_and_gyro() {
    let pad = GamepadState {
        motion: [1., -1., 0.],
        ..Default::default()
    };
    let raw = report(&pad, 123).0;
    assert_eq!(raw[..6], [128, 128, 128, 128, 8, 0]);
    assert_eq!(i16::from_le_bytes([raw[12], raw[13]]), 917);
    assert_eq!(i16::from_le_bytes([raw[14], raw[15]]), -917);
    assert_eq!(std::mem::size_of::<Report>(), 63)
}
