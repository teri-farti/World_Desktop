use wd_protocol::{DeviceId, GyroTarget, Permissions, Target, Tier};
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Slot {
    P1,
    P2,
    P3,
    P4,
}
#[derive(Debug, Default, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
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
#[cfg(windows)]
mod ds4;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use ds4::{ConfiguredDualShock, DualShock};
#[cfg(windows)]
pub use windows::*;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;

pub trait CouchSlots {
    fn assign(&mut self, peer: DeviceId, slot: Slot) -> Result<(), Error>;
    fn swap(&mut self, a: Slot, b: Slot) -> Result<(), Error>;
    fn release(&mut self, peer: DeviceId);
}
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Input {
    Stylus(Pen),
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
    Sensors {
        rates: [f32; 3],
        accel: [f32; 3],
        dt: f32,
        profile: wd_protocol::GyroProfile,
    },
    Calibrate(Vec<[f32; 3]>),
    // Sent only when a Windows owner has enabled physical desktop input.
    DesktopPointer {
        x: u16,
        y: u16,
        buttons: u8,
    },
    DesktopText(String),
    Wheel(i16),
}
pub enum SystemAction {
    WinR,
    CtrlShiftEsc,
    AltTab,
    WinX,
    CtrlAltDel,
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
    /// Also called while the client is idle and cannot send a release.
    fn check_focus(&mut self, target: &Target);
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
        SystemAction::CtrlAltDel,
        SystemAction::Uac,
    ] {
        assert!(blocked(Tier::GuestById, &rights, action));
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Pen {
    pub x: f32,
    pub y: f32,
    pub pressure: f32,
    pub tilt: [f32; 2],
    pub hover: bool,
    pub eraser: bool,
    pub barrel: bool,
}
impl Pen {
    pub fn valid(&self) -> bool {
        [self.x, self.y, self.pressure]
            .iter()
            .all(|v| (0.0..=1.0).contains(v))
            && self.tilt.iter().all(|a| (-90.0..=90.0).contains(a))
    }
}
pub const SLOTS: [Slot; 4] = [Slot::P1, Slot::P2, Slot::P3, Slot::P4];
pub struct Couch<B> {
    backend: B,
    peers: [Option<DeviceId>; 4],
}
impl<B: GamepadBackend> Couch<B> {
    pub fn new(backend: B) -> Self {
        Self {
            backend,
            peers: [None; 4],
        }
    }
    pub fn slot(&self, peer: DeviceId) -> Option<Slot> {
        SLOTS
            .into_iter()
            .find(|&s| self.peers[s as usize] == Some(peer))
    }
    pub fn auto(&mut self, peer: DeviceId) -> Result<Slot, Error> {
        let slot = SLOTS
            .into_iter()
            .find(|&s| self.peers[s as usize].is_none())
            .ok_or(Error::Occupied)?;
        self.assign(peer, slot)?;
        Ok(slot)
    }
    pub fn report(&mut self, peer: DeviceId, state: &GamepadState) -> Result<(), Error> {
        if !state.motion.iter().all(|v| v.is_finite()) {
            return Err(Error::Denied);
        }
        self.backend
            .report(self.slot(peer).ok_or(Error::Denied)?, state)
    }
    pub fn swap_gamepad_slots(&mut self, a: Slot, b: Slot) -> Result<(), Error> {
        self.swap(a, b)
    }
}
impl<B: GamepadBackend> CouchSlots for Couch<B> {
    fn assign(&mut self, peer: DeviceId, slot: Slot) -> Result<(), Error> {
        if self.slot(peer).is_some() || self.peers[slot as usize].is_some() {
            return Err(Error::Occupied);
        }
        self.backend.attach(slot)?;
        self.peers[slot as usize] = Some(peer);
        Ok(())
    }
    fn swap(&mut self, a: Slot, b: Slot) -> Result<(), Error> {
        if a == b || [a, b].iter().any(|&s| self.peers[s as usize].is_none()) {
            return Err(Error::Denied);
        }
        let reset = GamepadState::default();
        let first = self.backend.report(a, &reset);
        let second = self.backend.report(b, &reset);
        first.and(second)?;
        self.peers.swap(a as usize, b as usize);
        Ok(())
    }
    fn release(&mut self, peer: DeviceId) {
        if let Some(s) = self.slot(peer) {
            let _ = self.backend.report(s, &GamepadState::default());
            let _ = self.backend.detach(s);
            self.peers[s as usize] = None;
        }
    }
}

#[derive(Default)]
pub struct Motion {
    bias: [f32; 3],
    filtered: [f32; 3],
    fraction: [f32; 2],
}
impl Motion {
    /// Preserve device calibration, discard momentum and fractional pixels.
    pub fn reset_tracking(&mut self) {
        self.filtered = [0.; 3];
        self.fraction = [0.; 2];
    }
    pub fn calibrate(&mut self, samples: &[[f32; 3]]) -> Result<(), Error> {
        if samples.is_empty()
            || samples
                .iter()
                .flatten()
                .any(|v| !v.is_finite() || v.abs() > 1.)
        {
            return Err(Error::Denied);
        }
        *self = Self::default();
        for s in samples {
            for (i, &v) in s.iter().enumerate() {
                self.bias[i] += v / samples.len() as f32
            }
        }
        Ok(())
    }
    pub fn process(
        &mut self,
        rates: [f32; 3],
        accel: [f32; 3],
        dt: f32,
        p: &wd_protocol::GyroProfile,
    ) -> Result<Input, Error> {
        if !rates.iter().chain(&accel).all(|v| v.abs() <= 200.)
            || !(0.0001..=0.25).contains(&dt)
            || !(0.0..=1.0).contains(&p.smoothing)
            || !(0.0..=10000.).contains(&p.sensitivity)
        {
            return Err(Error::Denied);
        }
        let still = (accel.iter().map(|v| v * v).sum::<f32>().sqrt() - 9.81).abs() < 0.25;
        for (i, v) in rates.into_iter().enumerate() {
            let d = v - self.bias[i];
            if still && d.abs() < 0.015 {
                self.bias[i] += d * dt * 0.4
            }
            let sample = if d.abs() < 0.005 { 0. } else { d };
            self.filtered[i] += (sample - self.filtered[i]) * (1. - p.smoothing).max(0.01);
        }
        match p.target {
            GyroTarget::DualShock4 => Ok(Input::Gyro {
                axes: self.filtered.map(|a| a * p.sensitivity),
                target: GyroTarget::DualShock4,
            }),
            GyroTarget::RelativeMouse => {
                let mut out = [0; 2];
                for (i, v) in [-self.filtered[1], -self.filtered[0]]
                    .into_iter()
                    .enumerate()
                {
                    let dx = self.fraction[i] + v * p.sensitivity * dt;
                    out[i] = dx.trunc() as i32;
                    self.fraction[i] = dx.fract()
                }
                Ok(Input::Mouse {
                    dx: out[0],
                    dy: out[1],
                    buttons: 0,
                })
            }
        }
    }
}
/// Scan set 1, bit 8 denotes E0. Build the chord locally, including reverse order.
#[derive(Default)]
pub struct Guard {
    held: std::collections::HashSet<u16>,
    pointer_held: bool,
}
impl Guard {
    pub fn check(&mut self, tier: Tier, p: &Permissions, event: &Input) -> Result<(), Error> {
        let allowed = match event {
            Input::DesktopPointer { buttons, .. } => {
                tier == Tier::OwnDevice && p.mouse && buttons & !7 == 0
            }
            Input::Wheel(delta) => {
                tier == Tier::OwnDevice && p.mouse && delta.unsigned_abs() <= 1200
            }
            Input::DesktopText(text) => {
                tier == Tier::OwnDevice
                    && p.keyboard
                    && !text.is_empty()
                    && text.len() <= 4096
                    && !text.chars().any(char::is_control)
            }
            Input::Key { scan, down } if p.keyboard => {
                let k = *scan;
                let owner_key = tier == Tier::OwnDevice && matches!(k, 0x64..=0x6e | 0x76 | 0x145);
                if !owner_key
                    && !matches!(k,1..=0x58|0x11c|0x11d|0x135|0x137|0x138|0x147..=0x153|0x15b..=0x15d)
                {
                    return Err(Error::Denied);
                }
                if !down {
                    return self.held.remove(scan).then_some(()).ok_or(Error::Denied);
                }
                let has = |codes: &[u16]| codes.iter().any(|c| k == *c || self.held.contains(c));
                let ctrl = has(&[0x1d, 0x11d]);
                let shift = has(&[0x2a, 0x36]);
                let alt = has(&[0x38, 0x138]);
                if !matches!(tier, Tier::OwnDevice)
                    && (ctrl && has(&[0x2e, 0x2d, 0x2f, 0x152]) || shift && has(&[0x152, 0x153]))
                {
                    return Err(Error::Denied);
                }
                if blocked(tier, p, SystemAction::WinR)
                    && (has(&[0x15b, 0x15c])
                        || ctrl && shift && has(&[1])
                        || alt && has(&[0xf, 1])
                        || ctrl && alt && has(&[0x53, 0x153])
                        || ctrl && has(&[1]))
                {
                    return Err(Error::Denied);
                }
                self.held.insert(k);
                true
            }
            Input::Mouse { dx, dy, buttons } => {
                p.mouse
                    && dx.unsigned_abs() <= 32768
                    && dy.unsigned_abs() <= 32768
                    && buttons & !31 == 0
            }
            Input::Pen {
                x,
                y,
                pressure,
                tilt,
                hover,
            } => {
                p.stylus
                    && Pen {
                        x: *x,
                        y: *y,
                        pressure: *pressure,
                        tilt: *tilt,
                        hover: *hover,
                        barrel: false,
                        eraser: false,
                    }
                    .valid()
            }
            Input::Stylus(pen) => p.stylus && pen.valid(),
            Input::Gyro { axes, target } => {
                p.gyro
                    && axes.iter().all(|x| x.abs() <= 200.)
                    && match target {
                        GyroTarget::DualShock4 => p.gamepad,
                        GyroTarget::RelativeMouse => p.mouse,
                    }
            }
            Input::Pad(_, state) => {
                p.gamepad
                    && state.motion.iter().all(|x| x.is_finite())
                    && (p.gyro || state.motion == [0.; 3])
            }
            _ => false,
        };
        if !allowed {
            return Err(Error::Denied);
        }
        match event {
            Input::Mouse { buttons, .. } | Input::DesktopPointer { buttons, .. } => {
                self.pointer_held = *buttons != 0
            }
            Input::Pen { hover, .. } => self.pointer_held = !hover,
            Input::Stylus(p) => self.pointer_held = !p.hover || p.barrel,
            _ => {}
        }
        Ok(())
    }
    pub fn release(&mut self) -> Vec<Input> {
        self.pointer_held = false;
        let mut events: Vec<_> = self
            .held
            .drain()
            .map(|scan| Input::Key { scan, down: false })
            .collect();
        events.push(Input::Mouse {
            dx: 0,
            dy: 0,
            buttons: 0,
        });
        events
    }
}
pub trait SeatSink {
    fn focused(&self, target: &Target) -> bool;
    fn emit(&mut self, event: Input) -> Result<(), Error>;
}
pub struct Routed<S> {
    pub sink: S,
    pub guard: Guard,
}
impl<S: SeatSink> InputGuard for Routed<S> {
    fn check_focus(&mut self, target: &Target) {
        if (self.guard.pointer_held || !self.guard.held.is_empty()) && !self.sink.focused(target) {
            self.reset();
        }
    }
    fn inject_checked(
        &mut self,
        tier: Tier,
        target: &Target,
        rights: &Permissions,
        event: Input,
    ) -> Result<(), Error> {
        if !self.sink.focused(target) {
            self.reset();
            return Err(Error::Denied);
        }
        self.guard.check(tier, rights, &event)?;
        if let Err(e) = self.sink.emit(event) {
            self.reset();
            return Err(e);
        }
        Ok(())
    }
    fn reset(&mut self) {
        for e in self.guard.release() {
            let _ = self.sink.emit(e);
        }
    }
}
impl GamepadBackend for Box<dyn GamepadBackend> {
    fn attach(&mut self, s: Slot) -> Result<(), Error> {
        (**self).attach(s)
    }
    fn report(&mut self, s: Slot, g: &GamepadState) -> Result<(), Error> {
        (**self).report(s, g)
    }
    fn detach(&mut self, s: Slot) -> Result<(), Error> {
        (**self).detach(s)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Pads(Vec<Slot>, bool);
    impl GamepadBackend for Pads {
        fn attach(&mut self, _: Slot) -> Result<(), Error> {
            Ok(())
        }
        fn detach(&mut self, _: Slot) -> Result<(), Error> {
            Ok(())
        }
        fn report(&mut self, s: Slot, _: &GamepadState) -> Result<(), Error> {
            self.0.push(s);
            if self.1 {
                Err(Error::Disconnected)
            } else {
                Ok(())
            }
        }
    }
    #[test]
    fn swap_resets_both_and_reroutes() {
        let mut c = Couch::new(Pads::default());
        let a = DeviceId([1; 32]);
        let b = DeviceId([2; 32]);
        let x = c.auto(a).unwrap();
        let y = c.auto(b).unwrap();
        c.swap(x, y).unwrap();
        c.report(a, &GamepadState::default()).unwrap();
        assert_eq!(c.backend.0, [x, y, y]);
        c.backend.1 = true;
        assert!(c.swap(x, y).is_err());
        assert_eq!(c.slot(a), Some(y));
        assert_eq!(c.backend.0, [x, y, y, x, y]);
    }
    #[test]
    fn additional_function_keys_require_a_keyboard_owner() {
        let mut guard = Guard::default();
        let p = Permissions {
            keyboard: true,
            ..Default::default()
        };
        for scan in [100, 110, 118, 0x145] {
            let key = Input::Key { scan, down: true };
            assert!(guard.check(Tier::GuestById, &p, &key).is_err());
            assert!(guard
                .check(Tier::OwnDevice, &Permissions::default(), &key)
                .is_err());
            guard.check(Tier::OwnDevice, &p, &key).unwrap();
            guard
                .check(Tier::OwnDevice, &p, &Input::Key { scan, down: false })
                .unwrap();
        }
    }

    #[test]
    fn desktop_events_require_the_owner_and_matching_rights() {
        let p = Permissions {
            keyboard: true,
            mouse: true,
            ..Default::default()
        };
        for e in [
            Input::DesktopPointer {
                x: 1,
                y: 65535,
                buttons: 1,
            },
            Input::DesktopText("Привет".into()),
            Input::Wheel(-120),
        ] {
            let mut gate = Guard::default();
            for other in [Tier::GuestById, Tier::Friend, Tier::CloseFriend] {
                assert!(gate.check(other, &p, &e).is_err());
            }
            assert!(gate
                .check(Tier::OwnDevice, &Permissions::default(), &e)
                .is_err());
            assert!(gate.check(Tier::OwnDevice, &p, &e).is_ok());
        }
        for e in [
            Input::DesktopPointer {
                x: 1,
                y: 2,
                buttons: 128,
            },
            Input::DesktopText("\r".into()),
            Input::Wheel(i16::MIN),
        ] {
            assert!(Guard::default().check(Tier::OwnDevice, &p, &e).is_err());
        }
    }
    #[test]
    fn chords() {
        let rights = Permissions {
            keyboard: true,
            bypass_input_guard: true,
            ..Default::default()
        };
        for chord in [
            &[0x15b, 0x13][..],
            &[0x15c, 0x2d],
            &[0x1d, 0x36, 1],
            &[0x38, 0xf],
            &[0x11d, 0x138, 0x153],
            &[0xf, 0x38],
        ] {
            let mut g = Guard::default();
            assert!(chord.iter().any(|&scan| g
                .check(Tier::GuestById, &rights, &Input::Key { scan, down: true })
                .is_err()));
        }
    }
    #[test]
    fn stillness_after_reset_does_not_move_the_pointer() {
        let mut m = Motion::default();
        m.calibrate(&[[0.1; 3]; 32]).unwrap();
        let profile = wd_protocol::GyroProfile {
            target: GyroTarget::RelativeMouse,
            sensitivity: 1000.,
            smoothing: 0.9,
        };
        m.process([1.; 3], [0.; 3], 0.01, &profile).unwrap();
        m.reset_tracking();
        for _ in 0..12000 {
            assert_eq!(
                m.process([0.1; 3], [0., 0., 9.81], 0.005, &profile)
                    .unwrap(),
                Input::Mouse {
                    dx: 0,
                    dy: 0,
                    buttons: 0
                }
            );
        }
    }

    #[test]
    fn focus_loss_releases_held_input_on_original_sink() {
        #[derive(Default)]
        struct Sink(bool, Vec<Input>);
        impl SeatSink for Sink {
            fn focused(&self, t: &Target) -> bool {
                self.0 && *t == Target::Window(7)
            }
            fn emit(&mut self, e: Input) -> Result<(), Error> {
                self.1.push(e);
                Ok(())
            }
        }
        let mut route = Routed {
            sink: Sink(true, vec![]),
            guard: Guard::default(),
        };
        let rights = Permissions {
            keyboard: true,
            mouse: true,
            ..Default::default()
        };
        let key = |down| Input::Key { scan: 30, down };
        let button = |buttons| Input::Mouse {
            dx: 0,
            dy: 0,
            buttons,
        };
        for e in [key(true), button(1)] {
            route
                .inject_checked(Tier::GuestById, &Target::Window(7), &rights, e)
                .unwrap();
        }
        route.sink.0 = false;
        route.check_focus(&Target::Window(7));
        route.check_focus(&Target::Window(7));
        assert_eq!(route.sink.1, [key(true), button(1), key(false), button(0)]);
        route.sink.1.clear();
        assert_eq!(
            route.inject_checked(Tier::GuestById, &Target::Window(7), &rights, button(2)),
            Err(Error::Denied)
        );
        assert_eq!(route.sink.1, [button(0)]);
        assert!(blocked(
            Tier::OwnDevice,
            &Permissions {
                bypass_input_guard: true,
                ..Default::default()
            },
            SystemAction::Uac
        ));
    }

    #[test]
    fn calibrated_mouse() {
        let mut m = Motion::default();
        m.calibrate(&[[0.1; 3]; 10]).unwrap();
        let profile = wd_protocol::GyroProfile {
            target: GyroTarget::RelativeMouse,
            sensitivity: 1000.,
            smoothing: 0.5,
        };
        assert_eq!(
            m.process([0.1, 1.1, 0.1], [0., 0., 9.81], 0.01, &profile)
                .unwrap(),
            Input::Mouse {
                dx: -5,
                dy: 0,
                buttons: 0
            }
        );
    }
}
