use super::*;
use evdev::{
    uinput::VirtualDevice, AbsInfo, AbsoluteAxisCode as Axis, AbsoluteAxisEvent, AttributeSet,
    KeyCode as Key, KeyEvent, UinputAbsSetup,
};
fn device(
    name: &str,
    buttons: &[Key],
    axes: &[(Axis, i32, i32)],
) -> std::io::Result<VirtualDevice> {
    let mut keys = AttributeSet::<Key>::new();
    for &k in buttons {
        keys.insert(k)
    }
    let mut b = VirtualDevice::builder()?.name(name).with_keys(&keys)?;
    for &(axis, min, max) in axes {
        b = b.with_absolute_axis(&UinputAbsSetup::new(
            axis,
            AbsInfo::new(0, min, max, 0, 0, 1),
        ))?
    }
    b.build()
}
const BUTTONS: [Key; 16] = [
    Key::BTN_DPAD_UP,
    Key::BTN_DPAD_DOWN,
    Key::BTN_DPAD_LEFT,
    Key::BTN_DPAD_RIGHT,
    Key::BTN_START,
    Key::BTN_SELECT,
    Key::BTN_THUMBL,
    Key::BTN_THUMBR,
    Key::BTN_TL,
    Key::BTN_TR,
    Key::BTN_MODE,
    Key::BTN_TRIGGER,
    Key::BTN_SOUTH,
    Key::BTN_EAST,
    Key::BTN_WEST,
    Key::BTN_NORTH,
];
const AXES: [Axis; 9] = [
    Axis::ABS_X,
    Axis::ABS_Y,
    Axis::ABS_RX,
    Axis::ABS_RY,
    Axis::ABS_Z,
    Axis::ABS_RZ,
    Axis::ABS_MISC,
    Axis::ABS_TILT_X,
    Axis::ABS_TILT_Y,
];
#[derive(Default)]
pub struct Uinput([Option<VirtualDevice>; 4]);
impl GamepadBackend for Uinput {
    fn attach(&mut self, s: Slot) -> Result<(), Error> {
        let entry = &mut self.0[s as usize];
        if entry.is_some() {
            return Err(Error::Occupied);
        }
        *entry = Some(
            device(
                &format!("WorldDesktop {s:?}"),
                &BUTTONS,
                &AXES.map(|a| (a, -32768, 32767)),
            )
            .map_err(|_| Error::Disconnected)?,
        );
        Ok(())
    }
    fn report(&mut self, s: Slot, state: &GamepadState) -> Result<(), Error> {
        let mut events: Vec<_> = BUTTONS
            .iter()
            .enumerate()
            .map(|(i, &k)| *KeyEvent::new(k, ((state.buttons >> i) & 1) as i32))
            .collect();
        let values = state
            .axes
            .into_iter()
            .chain(state.motion.map(|v| (v * 1024.) as i16));
        for (axis, value) in AXES.into_iter().zip(values) {
            events.push(*AbsoluteAxisEvent::new(axis, value as i32))
        }
        self.0[s as usize]
            .as_mut()
            .ok_or(Error::Disconnected)?
            .emit(&events)
            .map_err(|_| Error::Disconnected)
    }
    fn detach(&mut self, s: Slot) -> Result<(), Error> {
        self.0[s as usize].take().ok_or(Error::Disconnected)?;
        Ok(())
    }
}
pub struct Digitizer(VirtualDevice);
impl Digitizer {
    pub fn open() -> std::io::Result<Self> {
        Self::named("WorldDesktop pen")
    }
    pub fn release(&mut self) -> Result<(), Error> {
        self.0
            .emit(
                &[
                    Key::BTN_TOUCH,
                    Key::BTN_STYLUS,
                    Key::BTN_TOOL_PEN,
                    Key::BTN_TOOL_RUBBER,
                ]
                .map(|key| *KeyEvent::new(key, 0)),
            )
            .map_err(|_| Error::Disconnected)
    }
    pub fn named(name: &str) -> std::io::Result<Self> {
        Ok(Self(device(
            name,
            &[
                Key::BTN_TOOL_PEN,
                Key::BTN_TOOL_RUBBER,
                Key::BTN_TOUCH,
                Key::BTN_STYLUS,
            ],
            &[
                (Axis::ABS_X, 0, 65535),
                (Axis::ABS_Y, 0, 65535),
                (Axis::ABS_PRESSURE, 0, 4096),
                (Axis::ABS_TILT_X, -90, 90),
                (Axis::ABS_TILT_Y, -90, 90),
            ],
        )?))
    }
    pub fn write(&mut self, p: &Pen) -> Result<(), Error> {
        if !p.valid() {
            return Err(Error::Denied);
        }
        self.0
            .emit(&[
                *KeyEvent::new(Key::BTN_TOOL_PEN, (!p.eraser) as i32),
                *KeyEvent::new(Key::BTN_TOOL_RUBBER, p.eraser as i32),
                *KeyEvent::new(Key::BTN_STYLUS, p.barrel as i32),
                *KeyEvent::new(Key::BTN_TOUCH, (!p.hover) as i32),
                *AbsoluteAxisEvent::new(Axis::ABS_X, (p.x * 65535.) as i32),
                *AbsoluteAxisEvent::new(Axis::ABS_Y, (p.y * 65535.) as i32),
                *AbsoluteAxisEvent::new(
                    Axis::ABS_PRESSURE,
                    if p.hover {
                        0
                    } else {
                        (p.pressure * 4096.) as i32
                    },
                ),
                *AbsoluteAxisEvent::new(Axis::ABS_TILT_X, p.tilt[0] as i32),
                *AbsoluteAxisEvent::new(Axis::ABS_TILT_Y, p.tilt[1] as i32),
            ])
            .map_err(|_| Error::Disconnected)
    }
}
