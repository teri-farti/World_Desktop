//! Parsec VDD 0.45 control protocol, see github.com/nomi-san/parsec-vdd.
//! Only a requested workspace creates a display. The doctor just queries the version.
use std::{
    ffi::OsString,
    fs::{File, OpenOptions},
    io,
    mem::size_of,
    os::windows::{ffi::OsStringExt, io::AsRawHandle},
    ptr::{null, null_mut},
    sync::mpsc,
    thread,
    time::Duration,
};
use wd_protocol::VideoProfile;
use windows_sys::{
    core::GUID,
    Win32::{
        Devices::DeviceAndDriverInstallation::*, Graphics::Gdi::*, System::IO::DeviceIoControl,
        UI::WindowsAndMessaging::EDD_GET_DEVICE_INTERFACE_NAME,
    },
};

const ADAPTER: GUID = GUID::from_u128(0x00b41627_04c4_429e_a26e_0265cf50c8fa);
const ADD: u32 = 0x22e004;
const REMOVE: u32 = 0x22a008;
const UPDATE: u32 = 0x22a00c;
const VERSION: u32 = 0x22e010;

fn control(device: &File, code: u32, index: u8) -> io::Result<u32> {
    let mut request = [0u8; 32];
    request[1] = index;
    let mut result = 0u32;
    let mut bytes = 0;
    // The file is synchronous, so both buffers live through completion.
    let ok = unsafe {
        DeviceIoControl(
            device.as_raw_handle(),
            code,
            request.as_ptr().cast(),
            32,
            (&mut result as *mut u32).cast(),
            4,
            &mut bytes,
            null_mut(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    if matches!(code, ADD | VERSION) && bytes != 4 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(result)
}

fn open() -> io::Result<File> {
    let mut paths = [0u16; 4096];
    let status = unsafe {
        CM_Get_Device_Interface_ListW(
            &ADAPTER,
            null(),
            paths.as_mut_ptr(),
            paths.len() as u32,
            CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
        )
    };
    if status != CR_SUCCESS || paths[0] == 0 {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "Install Parsec VDD or set WD_VDD_CLI",
        ));
    }
    let path = paths.split(|&v| v == 0).next().unwrap();
    OpenOptions::new()
        .read(true)
        .write(true)
        .open(OsString::from_wide(path))
}

pub fn probe() -> io::Result<u32> {
    control(&open()?, VERSION, 0)
}

pub(super) struct Display {
    index: u8,
    stop: mpsc::Sender<()>,
    worker: Option<thread::JoinHandle<io::Result<()>>>,
}

impl Display {
    pub fn create() -> io::Result<Self> {
        let device = open()?;
        let (stop, rx) = mpsc::channel();
        let (ready, added) = mpsc::sync_channel(1);
        let worker = thread::Builder::new().name("vdd".into()).spawn(move || {
            let index = control(&device, ADD, 0)?;
            if index >= 16 {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let index = index as u8;
            if ready.send(index).is_ok() {
                loop {
                    if control(&device, UPDATE, 0).is_err()
                        || rx.recv_timeout(Duration::from_millis(100))
                            != Err(mpsc::RecvTimeoutError::Timeout)
                    {
                        break;
                    }
                }
            }
            control(&device, REMOVE, index).map(|_| ())
        })?;
        match added.recv() {
            Ok(index) => Ok(Self {
                index,
                stop,
                worker: Some(worker),
            }),
            Err(_) => Err(worker
                .join()
                .ok()
                .and_then(Result::err)
                .unwrap_or_else(|| io::ErrorKind::BrokenPipe.into())),
        }
    }

    // Only operate on the exact monitor returned by this adapter. Never
    // change the mode of a coincidentally hot-plugged physical display.
    pub fn device_name(&self, monitor: usize) -> Option<[u16; 32]> {
        if self.worker.as_ref()?.is_finished() {
            return None;
        }
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let mut device = DISPLAY_DEVICEW {
            cb: size_of::<DISPLAY_DEVICEW>() as u32,
            ..Default::default()
        };
        unsafe {
            if GetMonitorInfoW(monitor as _, &mut info.monitorInfo) == 0
                || EnumDisplayDevicesW(
                    info.szDevice.as_ptr(),
                    0,
                    &mut device,
                    EDD_GET_DEVICE_INTERFACE_NAME,
                ) == 0
            {
                return None;
            }
        }
        matches_id(&String::from_utf16_lossy(&device.DeviceID), self.index).then_some(info.szDevice)
    }

    pub fn stop(&mut self) -> io::Result<()> {
        if let Some(worker) = self.worker.take() {
            let _ = self.stop.send(());
            worker.join().map_err(|_| io::ErrorKind::BrokenPipe)??;
        }
        Ok(())
    }
}

impl Drop for Display {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

fn matches_id(path: &str, index: u8) -> bool {
    let id = path.to_ascii_uppercase();
    id.contains("#PSCCDD0#") && id.contains(&format!("&UID{}#", 256 + u32::from(index)))
}

pub(super) fn set_mode(name: &[u16; 32], profile: &VideoProfile) -> io::Result<()> {
    let mode = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        dmFields: DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYFREQUENCY,
        dmPelsWidth: profile.width,
        dmPelsHeight: profile.height,
        dmDisplayFrequency: profile.fps.into(),
        ..Default::default()
    };
    let status = unsafe {
        ChangeDisplaySettingsExW(name.as_ptr(), &mode, null_mut(), CDS_FULLSCREEN, null())
    };
    if status != DISP_CHANGE_SUCCESSFUL {
        return Err(io::Error::other(format!(
            "Unsupported Parsec VDD mode ({status})"
        )));
    }
    Ok(())
}

#[test]
fn match_only_owned_virtual_monitor() {
    let path = r"\\?\DISPLAY#PSCCDD0#5&123&0&UID257#{guid}";
    assert!(matches_id(path, 1));
    assert!(!matches_id(path, 0));
    assert!(!matches_id(&path.replace("PSCCDD0", "GENERIC"), 1));
    assert!(!matches_id(&path.replace("257", "2570"), 1));
}
