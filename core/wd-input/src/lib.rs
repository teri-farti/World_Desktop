use wd_protocol::{DeviceId, GyroTarget, Permissions, Target, Tier};
#[derive(Clone, Copy)]
pub enum Slot {
    P1,
    P2,
    P3,
    P4,
}
pub struct GamepadState {
    pub buttons: u32,
    pub axes: [i16; 6],
    pub motion: [f32; 3],
}
#[derive(Debug, PartialEq)]
pub enum Error {
    Unsupported,
    Denied,
    Occupied,
    Disconnected,
}
pub trait GamepadBackend: Send {
    fn attach(&mut self, slot: Slot) -> Result<(), Error>;
    fn report(&mut self, slot: Slot, state: &GamepadState) -> Result<(), Error>;
    fn detach(&mut self, slot: Slot) -> Result<(), Error>;
}
/// Never install or access a driver from a stub.
#[cfg(any(feature = "windows", feature = "linux"))]
macro_rules! backend {
    ($name:ident) => {
        pub struct $name;
        impl GamepadBackend for $name {
            fn attach(&mut self, _: Slot) -> Result<(), Error> {
                Err(Error::Unsupported)
            }
            fn report(&mut self, _: Slot, _: &GamepadState) -> Result<(), Error> {
                Err(Error::Unsupported)
            }
            fn detach(&mut self, _: Slot) -> Result<(), Error> {
                Err(Error::Unsupported)
            }
        }
    };
}
#[cfg(feature = "windows")]
backend!(ViGEmBus);
#[cfg(feature = "linux")]
backend!(Uinput);

pub trait CouchSlots {
    fn assign(&mut self, peer: DeviceId, slot: Slot) -> Result<(), Error>;
    fn swap(&mut self, a: Slot, b: Slot) -> Result<(), Error>;
    fn release(&mut self, peer: DeviceId);
}
pub enum Input {
    Key {
        scan: u16,
        down: bool,
    },
    Mouse {
        dx: i32,
        dy: i32,
        buttons: u8,
    },
    Pen {
        x: f32,
        y: f32,
        pressure: f32,
        tilt: [f32; 2],
        hover: bool,
    },
    Gyro {
        axes: [f32; 3],
        target: GyroTarget,
    },
    Pad(Slot, GamepadState),
}
pub enum SystemAction {
    WinR,
    CtrlShiftEsc,
    AltTab,
    WinX,
    Uac,
}
/// Resolve chords from accumulated key state and check focus on the host.
pub trait InputGuard {
    fn inject_checked(
        &mut self,
        tier: Tier,
        target: &Target,
        rights: &Permissions,
        event: Input,
    ) -> Result<(), Error>;
    fn reset(&mut self);
}
pub fn blocked(tier: Tier, rights: &Permissions, action: SystemAction) -> bool {
    matches!(tier, Tier::GuestById | Tier::Friend)
        || matches!(action, SystemAction::Uac)
        || !rights.bypass_input_guard
}
#[test]
fn guest_cannot_bypass() {
    let rights = Permissions {
        bypass_input_guard: true,
        ..Default::default()
    };
    for action in [
        SystemAction::WinR,
        SystemAction::CtrlShiftEsc,
        SystemAction::AltTab,
        SystemAction::WinX,
        SystemAction::Uac,
    ] {
        assert!(blocked(Tier::GuestById, &rights, action));
    }
}
