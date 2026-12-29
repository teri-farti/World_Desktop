use wd_protocol::{TabletLink, VideoProfile, WorkspaceId};
#[derive(Clone, Copy, PartialEq)]
pub enum DisplayBackend {
    IddCx,
    HeadlessWayland,
    Gamescope,
}
pub enum GuestSandbox {
    WindowsAppContainer,
    WindowsRestrictedUser { sid: String },
    LinuxNamespace { uid: u32, slice: String },
}
pub struct Seat {
    pub id: WorkspaceId,
    pub display: u64,
    pub audio_bus: u64,
    pub input_bus: u64,
}
pub trait WorkspaceManager {
    type Error;
    fn create_display(
        &mut self,
        backend: DisplayBackend,
        profile: VideoProfile,
    ) -> Result<u64, Self::Error>;
    fn create_isolated(&mut self, display: u64, sandbox: GuestSandbox)
        -> Result<Seat, Self::Error>;
    fn launch(&mut self, seat: WorkspaceId, approved_app: u64) -> Result<(), Self::Error>;
    fn move_active_window(&mut self, from: u64, to: u64) -> Result<(), Self::Error>;
    fn tablet(&mut self, display: u64, link: TabletLink, pen: bool) -> Result<(), Self::Error>;
    fn destroy(&mut self, seat: WorkspaceId) -> Result<(), Self::Error>;
}
#[cfg(feature = "windows")]
#[path = "../../../drivers/windows-vdd/ipc.rs"]
pub mod ipc;
#[cfg(windows)]
mod parsec;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use parsec::probe as probe_parsec;
#[cfg(windows)]
pub use windows::{GuestWindow, Native, WindowTransfer};
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod sway;
#[cfg(target_os = "linux")]
pub use linux::{GuestSink, Native};
#[cfg(target_os = "linux")]
pub use sway::{outputs, Monitor, WindowTransfer};

#[cfg(any(windows, target_os = "linux"))]
mod seats {
    use super::*;
    use rand::{rngs::OsRng, RngCore};
    use std::{collections::HashMap, io, path::PathBuf};
    struct Display {
        native: Native,
        seat: Option<WorkspaceId>,
        tablet: Option<(TabletLink, bool)>,
    }
    #[derive(Default)]
    pub struct Workspaces {
        displays: HashMap<u64, Display>,
        apps: HashMap<u64, PathBuf>,
    }
    fn denied() -> io::Error {
        io::ErrorKind::PermissionDenied.into()
    }
    #[cfg(windows)]
    type Bus = std::sync::Arc<wd_audio::Cable>;
    #[cfg(target_os = "linux")]
    type Bus = wd_audio::SeatBus;
    impl Workspaces {
        pub fn audio(&self, id: WorkspaceId) -> io::Result<Bus> {
            self.displays
                .values()
                .find(|d| d.seat == Some(id))
                .ok_or_else(denied)?
                .native
                .audio()
        }
        #[cfg(target_os = "linux")]
        pub fn monitor(&self, display: u64) -> io::Result<Monitor> {
            let d = self.displays.get(&display).ok_or_else(denied)?;
            if d.seat.is_some() {
                return Err(denied());
            }
            d.native.monitor()
        }
        #[cfg(target_os = "linux")]
        pub fn channel(
            &self,
            id: WorkspaceId,
        ) -> io::Result<(wd_capture::linux::SeatFeed, GuestSink)> {
            self.displays
                .values()
                .find(|d| d.seat == Some(id))
                .ok_or_else(denied)?
                .native
                .channel(id)
        }
        #[cfg(windows)]
        pub fn window(&self, id: WorkspaceId) -> io::Result<GuestWindow> {
            self.displays
                .values()
                .find(|d| d.seat == Some(id))
                .ok_or_else(denied)?
                .native
                .window(id)
        }
        pub fn approve(&mut self, app: PathBuf) -> io::Result<u64> {
            if !app.is_absolute() || !app.is_file() {
                return Err(denied());
            }
            let id = OsRng.next_u64();
            self.apps.insert(id, app.canonicalize()?);
            Ok(id)
        }
        pub fn remove(&mut self, display: u64) -> io::Result<()> {
            let d = self.displays.get_mut(&display).ok_or_else(denied)?;
            d.native.stop()?;
            self.displays.remove(&display);
            Ok(())
        }
        pub fn pen_enabled(&self, display: u64) -> bool {
            self.displays
                .get(&display)
                .is_some_and(|d| d.seat.is_none() && matches!(d.tablet, Some((_, true))))
        }
        pub fn source(&self, display: u64) -> io::Result<u64> {
            let d = self.displays.get(&display).ok_or_else(denied)?;
            if d.seat.is_some() {
                return Err(denied());
            }
            d.native.source()
        }
    }
    impl WorkspaceManager for Workspaces {
        type Error = io::Error;
        fn create_display(&mut self, b: DisplayBackend, p: VideoProfile) -> io::Result<u64> {
            p.validate()?;
            // JSON integers must round-trip through Dart's signed 64-bit int.
            let id = OsRng.next_u64() & i64::MAX as u64;
            let name = format!("wd-{}", hex::encode(id.to_be_bytes()));
            let native = Native::create(b, p, name)?;
            self.displays.insert(
                id,
                Display {
                    native,
                    seat: None,
                    tablet: None,
                },
            );
            Ok(id)
        }
        fn create_isolated(&mut self, display: u64, sandbox: GuestSandbox) -> io::Result<Seat> {
            #[cfg(target_os = "linux")]
            if let GuestSandbox::LinuxNamespace { uid, .. } = &sandbox {
                if self.displays.values().any(|d| d.native.uid() == Some(*uid)) {
                    return Err(io::ErrorKind::AlreadyExists.into());
                }
            }
            let d = self.displays.get_mut(&display).ok_or_else(denied)?;
            if d.seat.is_some() || d.tablet.is_some() {
                return Err(denied());
            }
            let mut bytes = [0; 16];
            OsRng.fill_bytes(&mut bytes);
            let id = WorkspaceId(bytes);
            d.native.isolate(sandbox)?;
            d.seat = Some(id);
            Ok(Seat {
                id,
                display,
                audio_bus: OsRng.next_u64(),
                input_bus: OsRng.next_u64(),
            })
        }
        fn launch(&mut self, id: WorkspaceId, app: u64) -> io::Result<()> {
            let path = self.apps.remove(&app).ok_or_else(denied)?;
            let d = self
                .displays
                .values_mut()
                .find(|d| d.seat == Some(id))
                .ok_or_else(denied)?;
            d.native.launch(&path)
        }
        fn move_active_window(&mut self, from: u64, to: u64) -> io::Result<()> {
            let d = self.displays.get_mut(&to).ok_or_else(denied)?;
            if d.seat.is_some() {
                return Err(denied());
            }
            d.native.move_window(from)
        }
        fn tablet(&mut self, display: u64, link: TabletLink, pen: bool) -> io::Result<()> {
            let d = self.displays.get_mut(&display).ok_or_else(denied)?;
            if d.seat.is_some() {
                return Err(denied());
            }
            d.native.source()?;
            d.tablet = Some((link, pen));
            Ok(())
        }
        fn destroy(&mut self, id: WorkspaceId) -> io::Result<()> {
            let key = *self
                .displays
                .iter()
                .find(|(_, d)| d.seat == Some(id))
                .ok_or_else(denied)?
                .0;
            self.remove(key)
        }
    }
}
#[cfg(any(windows, target_os = "linux"))]
pub use seats::Workspaces;
