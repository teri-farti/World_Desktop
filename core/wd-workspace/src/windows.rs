use super::*;
use std::{
    io,
    mem::size_of,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::Command,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    Security::{Isolation::*, *},
    System::{JobObjects::*, StationsAndDesktops::*, Threading::*},
    UI::WindowsAndMessaging::*,
};
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn check(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
fn denied() -> io::Error {
    io::ErrorKind::PermissionDenied.into()
}
fn monitors() -> io::Result<Vec<usize>> {
    unsafe extern "system" fn collect(h: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> i32 {
        unsafe { (*(data as *mut Vec<usize>)).push(h as usize) };
        1
    }
    let mut ids = Vec::new();
    unsafe {
        check(EnumDisplayMonitors(
            null_mut(),
            null(),
            Some(collect),
            &mut ids as *mut _ as isize,
        ))?
    }
    Ok(ids)
}
#[derive(Default)]
pub struct WindowTransfer {
    saved: Option<(usize, u32, RECT)>,
}
impl WindowTransfer {
    pub fn send(&mut self, from: u64, to: u64) -> io::Result<u64> {
        if self.saved.is_some() || from == to {
            return Err(denied());
        }
        unsafe {
            let h = GetForegroundWindow();
            let mut pid = 0;
            let mut r = RECT::default();
            if h.is_null()
                || GetWindowThreadProcessId(h, &mut pid) == 0
                || MonitorFromWindow(h, MONITOR_DEFAULTTONULL) as u64 != from
                || IsIconic(h) != 0
                || IsZoomed(h) != 0
            {
                return Err(denied());
            }
            check(GetWindowRect(h, &mut r))?;
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            check(GetMonitorInfoW(to as _, &mut info))?;
            let work = info.rcWork;
            if GetForegroundWindow() != h {
                return Err(denied());
            }
            check(SetWindowPos(
                h,
                null_mut(),
                work.left,
                work.top,
                (r.right - r.left).min(work.right - work.left),
                (r.bottom - r.top).min(work.bottom - work.top),
                SWP_NOZORDER | SWP_NOACTIVATE,
            ))?;
            self.saved = Some((h as usize, pid, r));
            Ok(h as u64)
        }
    }
    pub fn restore(&mut self) -> io::Result<u64> {
        let (h, pid, r) = self.saved.ok_or_else(denied)?;
        let mut current = 0;
        unsafe {
            if GetWindowThreadProcessId(h as _, &mut current) == 0 || current != pid {
                return Err(denied());
            }
            check(SetWindowPos(
                h as _,
                null_mut(),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            ))?
        }
        self.saved = None;
        Ok(h as u64)
    }
}
pub struct Native {
    cli: PathBuf,
    name: String,
    monitor: usize,
    window: WindowTransfer,
    container: Option<Container>,
    active: bool,
}
impl Native {
    fn run(cli: &Path, args: &[&str]) -> io::Result<()> {
        if !Command::new(cli).args(args).status()?.success() {
            return Err(io::Error::other("VDD rejected request"));
        }
        Ok(())
    }
    pub fn create(b: DisplayBackend, p: VideoProfile, name: String) -> io::Result<Self> {
        if b != DisplayBackend::IddCx {
            return Err(io::ErrorKind::Unsupported.into());
        }
        let cli = PathBuf::from(std::env::var_os("WD_VDD_CLI").ok_or(io::ErrorKind::NotFound)?);
        if !cli.is_absolute() {
            return Err(denied());
        }
        let before = monitors()?;
        Self::run(
            &cli,
            &[
                "add",
                "--name",
                &name,
                &format!("{}x{}@{}", p.width, p.height, p.fps),
            ],
        )?;
        let mut d = Self {
            cli,
            name,
            monitor: 0,
            window: WindowTransfer::default(),
            container: None,
            active: true,
        };
        for _ in 0..50 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            let new: Vec<_> = monitors()?
                .into_iter()
                .filter(|h| !before.contains(h))
                .collect();
            if let [h] = new.as_slice() {
                d.monitor = *h;
                return Ok(d);
            }
            if new.len() > 1 {
                return Err(denied());
            }
        }
        Err(io::ErrorKind::TimedOut.into())
    }
    pub fn source(&self) -> io::Result<u64> {
        if self.active && monitors()?.contains(&self.monitor) {
            Ok(self.monitor as u64)
        } else {
            Err(denied())
        }
    }
    pub fn isolate(&mut self, sandbox: GuestSandbox) -> io::Result<()> {
        if !matches!(sandbox, GuestSandbox::WindowsAppContainer) {
            return Err(denied());
        }
        self.container = Some(Container::new(&self.name)?);
        Ok(())
    }
    pub fn launch(&mut self, app: &Path) -> io::Result<()> {
        self.container.as_ref().ok_or_else(denied)?.launch(app)
    }
    pub fn move_window(&mut self, from: u64) -> io::Result<()> {
        let to = self.source()?;
        self.window.send(from, to)?;
        Ok(())
    }
    pub fn stop(&mut self) -> io::Result<()> {
        self.container.take();
        if self.window.saved.is_some() {
            let _ = self.window.restore();
        }
        if self.active {
            Self::run(&self.cli, &["remove", &self.name])?;
            self.active = false
        }
        Ok(())
    }
}
impl Drop for Native {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

/// A distinct no-capability AppContainer and desktop per seat. Child execution
/// starts only after successful assignment to the kill-on-close job.
struct Container {
    name: Vec<u16>,
    sid: usize,
    desktop: usize,
    job: usize,
}
impl Container {
    fn new(label: &str) -> io::Result<Self> {
        let name = wide(label);
        let mut sid = null_mut();
        unsafe {
            let hr = CreateAppContainerProfile(
                name.as_ptr(),
                name.as_ptr(),
                name.as_ptr(),
                null(),
                0,
                &mut sid,
            );
            if hr < 0 {
                return Err(io::Error::from_raw_os_error(hr));
            }
            let mut c = Self {
                name,
                sid: sid as usize,
                desktop: 0,
                job: 0,
            };
            c.desktop = CreateDesktopW(
                c.name.as_ptr(),
                null(),
                null(),
                0,
                DESKTOP_CREATEWINDOW
                    | DESKTOP_CREATEMENU
                    | DESKTOP_READOBJECTS
                    | DESKTOP_WRITEOBJECTS,
                null(),
            ) as usize;
            if c.desktop == 0 {
                return Err(io::Error::last_os_error());
            }
            c.job = CreateJobObjectW(null(), null()) as usize;
            if c.job == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            check(SetInformationJobObject(
                c.job as _,
                JobObjectExtendedLimitInformation,
                &limits as *const _ as _,
                size_of_val(&limits) as u32,
            ))?;
            Ok(c)
        }
    }
    fn launch(&self, path: &Path) -> io::Result<()> {
        let exe: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut desktop = self.name.clone();
        let mut size = 0;
        let caps = SECURITY_CAPABILITIES {
            AppContainerSid: self.sid as _,
            ..Default::default()
        };
        unsafe {
            InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut size);
            if size == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut buf = vec![0usize; size.div_ceil(size_of::<usize>())];
            let list = buf.as_mut_ptr().cast();
            check(InitializeProcThreadAttributeList(list, 1, 0, &mut size))?;
            let mut info = STARTUPINFOEXW::default();
            info.StartupInfo.cb = size_of_val(&info) as u32;
            info.StartupInfo.lpDesktop = desktop.as_mut_ptr();
            info.lpAttributeList = list;
            let mut process = PROCESS_INFORMATION::default();
            let env = [0u16; 2];
            let cwd = wide("C:\\Windows\\System32");
            let result = check(UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES as usize,
                &caps as *const _ as _,
                size_of_val(&caps),
                null_mut(),
                null(),
            ))
            .and_then(|_| {
                check(CreateProcessW(
                    exe.as_ptr(),
                    null_mut(),
                    null(),
                    null(),
                    0,
                    CREATE_SUSPENDED | EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
                    env.as_ptr().cast(),
                    cwd.as_ptr(),
                    &info.StartupInfo,
                    &mut process,
                ))
            });
            DeleteProcThreadAttributeList(list);
            result?;
            let assigned = check(AssignProcessToJobObject(self.job as _, process.hProcess))
                .and_then(|_| check((ResumeThread(process.hThread) != u32::MAX) as i32));
            if assigned.is_err() {
                TerminateProcess(process.hProcess, 1);
            }
            CloseHandle(process.hThread);
            CloseHandle(process.hProcess);
            assigned
        }
    }
}
impl Drop for Container {
    fn drop(&mut self) {
        unsafe {
            if self.job != 0 {
                CloseHandle(self.job as _);
            }
            if self.desktop != 0 {
                CloseDesktop(self.desktop as _);
            }
            FreeSid(self.sid as _);
            DeleteAppContainerProfile(self.name.as_ptr());
        }
    }
}
