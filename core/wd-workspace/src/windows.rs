use super::*;
use std::sync::{Arc, Weak};
use std::{
    io,
    mem::size_of,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::Command,
    ptr::{null, null_mut},
};
use wd_input::{SeatSink, WindowSink};
use wd_protocol::Target;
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
    saved: Option<(usize, u32, WINDOWPLACEMENT, u64)>,
}
impl WindowTransfer {
    pub fn assigned(&self, window: u64) -> bool {
        self.saved.is_some_and(|(hwnd, pid, _, _)| {
            hwnd as u64 == window && wd_audio::window_pid(window).ok() == Some(pid)
        })
    }

    /// Only explicitly selected, visible application windows may be placed.
    /// Do not activate the game or redirect the desktop keyboard.
    pub fn place(&mut self, window: u64, to: u64) -> io::Result<()> {
        self.move_to(window, to, true)
    }

    fn move_to(&mut self, window: u64, to: u64, fit: bool) -> io::Result<()> {
        let h = window as HWND;
        let pid = wd_audio::window_pid(window)?;
        let mut original = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        unsafe {
            if self.saved.is_some() {
                return Err(io::Error::other("Сначала верните предыдущее окно."));
            }
            if pid == std::process::id()
                || h == GetShellWindow()
                || h == GetDesktopWindow()
                || IsWindowVisible(h) == 0
                || GetAncestor(h, GA_ROOT) != h
            {
                return Err(io::Error::other(
                    "Выберите отдельное окно приложения или игры.",
                ));
            }
            if MonitorFromWindow(h, MONITOR_DEFAULTTONULL) as u64 == to {
                return Err(io::Error::other("Окно уже находится на этом мониторе."));
            }
            check(GetWindowPlacement(h, &mut original))?;
            check(GetMonitorInfoW(to as _, &mut info))?;
            let maximized = IsZoomed(h) != 0;
            if maximized || IsIconic(h) != 0 {
                let mut normal = original;
                normal.flags = 0;
                normal.showCmd = SW_SHOWNOACTIVATE as u32;
                check(SetWindowPlacement(h, &normal))?;
            }
            self.saved = Some((h as usize, pid, original, to));
            let work = info.rcWork;
            let r = original.rcNormalPosition;
            let width = work.right - work.left;
            let height = work.bottom - work.top;
            let fill = fit || maximized;
            let result = check(SetWindowPos(
                h,
                null_mut(),
                work.left,
                work.top,
                if fill {
                    width
                } else {
                    (r.right - r.left).min(width)
                },
                if fill {
                    height
                } else {
                    (r.bottom - r.top).min(height)
                },
                SWP_NOZORDER | SWP_NOACTIVATE,
            ))
            .and_then(|_| self.pid());
            if let Err(e) = result {
                let _ = self.restore();
                return Err(io::Error::other(format!("Не удалось перенести окно. Проверьте оконный режим и уровень прав приложения. {e}")));
            }
        }
        Ok(())
    }
    pub fn pid(&self) -> io::Result<u32> {
        let (hwnd, pid, _, display) = self.saved.ok_or_else(denied)?;
        if unsafe { MonitorFromWindow(hwnd as _, MONITOR_DEFAULTTONULL) as u64 } != display {
            return Err(denied());
        }
        if wd_audio::window_pid(hwnd as u64)? != pid {
            return Err(denied());
        }
        Ok(pid)
    }
    pub fn send(&mut self, from: u64, to: u64) -> io::Result<u64> {
        if let Some((hwnd, pid, _, _)) = self.saved {
            let mut current = 0;
            if unsafe { GetWindowThreadProcessId(hwnd as _, &mut current) } == 0 || current != pid {
                self.saved = None;
            }
        }
        unsafe {
            let h = GetForegroundWindow();
            if h.is_null()
                || from == 0
                || MonitorFromWindow(h, MONITOR_DEFAULTTONULL) as u64 != from
            {
                return Err(io::Error::other(
                    "Активное окно сменилось. Выберите его в карточке монитора.",
                ));
            }
            self.move_to(h as u64, to, false)?;
            Ok(h as u64)
        }
    }
    pub fn restore(&mut self) -> io::Result<u64> {
        let (h, pid, original, _) = self.saved.ok_or_else(denied)?;
        let mut current = 0;
        unsafe {
            if GetWindowThreadProcessId(h as _, &mut current) == 0 || current != pid {
                self.saved = None;
                return Err(io::Error::other("Перенесённое окно уже закрыто."));
            }
            check(SetWindowPlacement(h as _, &original))?
        }
        self.saved = None;
        Ok(h as u64)
    }
}
enum Driver {
    Cli(PathBuf),
    Parsec(parsec::Display),
}
pub struct Native {
    driver: Driver,
    name: String,
    monitor: usize,
    window: WindowTransfer,
    container: Option<Arc<Container>>,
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
        let before = monitors()?;
        let driver = if let Some(cli) = std::env::var_os("WD_VDD_CLI") {
            let cli = PathBuf::from(cli);
            if !cli.is_absolute() {
                return Err(denied());
            }
            Self::run(
                &cli,
                &[
                    "add",
                    "--name",
                    &name,
                    &format!("{}x{}@{}", p.width, p.height, p.fps),
                ],
            )?;
            Driver::Cli(cli)
        } else {
            Driver::Parsec(parsec::Display::create()?)
        };
        let mut d = Self {
            driver,
            name,
            monitor: 0,
            window: WindowTransfer::default(),
            container: None,
            active: true,
        };
        let mut mode_set = false;
        for _ in 0..50 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            if let Driver::Parsec(display) = &d.driver {
                if let Some((h, device)) = monitors()?
                    .into_iter()
                    .find_map(|h| display.device_name(h).map(|name| (h, name)))
                {
                    if !mode_set {
                        parsec::set_mode(&device, &p)?;
                        mode_set = true;
                        continue; // a mode change can invalidate the original HMONITOR
                    }
                    d.monitor = h;
                    return Ok(d);
                }
                continue;
            }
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
        if !self.active {
            return Err(denied());
        }
        // Adding a second virtual display may invalidate the first HMONITOR.
        // Re-resolve by driver identity, never by enumeration order.
        monitors()?
            .into_iter()
            .find(|&m| match &self.driver {
                Driver::Parsec(d) => d.device_name(m).is_some(),
                Driver::Cli(_) => m == self.monitor,
            })
            .map(|m| m as u64)
            .ok_or_else(denied)
    }
    pub fn isolate(&mut self, sandbox: GuestSandbox) -> io::Result<()> {
        if !matches!(sandbox, GuestSandbox::WindowsAppContainer) {
            return Err(denied());
        }
        let mut c = Container::new(&self.name)?;
        c.cable = Some(Arc::new(wd_audio::Cable::reserve()?));
        self.container = Some(Arc::new(c));
        Ok(())
    }
    pub(super) fn audio(&self) -> io::Result<Arc<wd_audio::Cable>> {
        self.container
            .as_ref()
            .and_then(|c| c.cable.clone())
            .ok_or_else(denied)
    }
    pub(super) fn window(&self, seat: WorkspaceId) -> io::Result<GuestWindow> {
        let container = self.container.as_ref().ok_or_else(denied)?;
        let (hwnd, pid) = container.find_window(None).ok_or_else(denied)?;
        Ok(GuestWindow {
            owner: Arc::downgrade(container),
            seat,
            hwnd,
            pid,
        })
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
            match &mut self.driver {
                Driver::Cli(cli) => Self::run(cli, &["remove", &self.name])?,
                Driver::Parsec(display) => display.stop()?,
            }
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
    bindings: std::sync::Mutex<Vec<wd_audio::Binding>>,
    cable: Option<Arc<wd_audio::Cable>>,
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
                bindings: Default::default(),
                cable: None,
            };
            let name = c.name.clone();
            let sid = sid_text(sid)?;
            // CreateDesktop assigns the new desktop to its calling thread.
            // Never make that call from the Flutter or connection thread.
            c.desktop = std::thread::Builder::new()
                .name("new-desktop".into())
                .spawn(move || new_desktop(&name, &sid))?
                .join()
                .map_err(|_| denied())??;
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
    fn environment(&self) -> io::Result<(Vec<u16>, Vec<u16>)> {
        use windows_sys::Win32::System::{
            Com::CoTaskMemFree, SystemInformation::GetWindowsDirectoryW,
        };
        let mut path = [0u16; 32768];
        let count = unsafe { GetWindowsDirectoryW(path.as_mut_ptr(), path.len() as u32) } as usize;
        if count == 0 || count >= path.len() {
            return Err(denied());
        }
        let win = String::from_utf16(&path[..count]).map_err(|_| denied())?;
        let sid = wide(&sid_text(self.sid as _)?);
        let mut raw = null_mut();
        let home = unsafe {
            let hr = GetAppContainerFolderPath(sid.as_ptr(), &mut raw);
            if hr < 0 {
                return Err(io::Error::from_raw_os_error(hr));
            }
            if raw.is_null() {
                return Err(denied());
            }
            let mut n = 0;
            while *raw.add(n) != 0 {
                n += 1;
            }
            let name = String::from_utf16(std::slice::from_raw_parts(raw, n));
            CoTaskMemFree(raw.cast());
            name.map_err(|_| denied())?
        };
        let mut env = Vec::new();
        for entry in [
            format!("APPDATA={home}"),
            format!("LOCALAPPDATA={home}"),
            format!(r"PATH={win}\System32;{win}"),
            format!("SystemRoot={win}"),
            format!("TEMP={home}"),
            format!("TMP={home}"),
            format!("USERPROFILE={home}"),
            format!("windir={win}"),
        ] {
            env.extend(wide(&entry));
        }
        env.push(0);
        Ok((env, wide(&home)))
    }
    fn launch(&self, path: &Path) -> io::Result<()> {
        let exe: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut desktop = self.name.clone();
        let (env, cwd) = self.environment()?;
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
                .and_then(|_| {
                    if let Some(cable) = &self.cable {
                        self.bindings
                            .lock()
                            .map_err(|_| denied())?
                            .push(cable.bind(process.dwProcessId)?);
                    }
                    Ok(())
                })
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
        if let Ok(bindings) = self.bindings.get_mut() {
            bindings.clear()
        }
        unsafe {
            if self.job != 0 {
                // A kill-on-close job may still own files when profile deletion
                // starts. Wait for this job only, with a bounded timeout.
                TerminateJobObject(self.job as _, 1);
                for _ in 0..100 {
                    let mut state = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
                    if QueryInformationJobObject(
                        self.job as _,
                        JobObjectBasicAccountingInformation,
                        &mut state as *mut _ as _,
                        size_of_val(&state) as u32,
                        null_mut(),
                    ) == 0
                        || state.ActiveProcesses == 0
                    {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                CloseHandle(self.job as _);
            }
            if self.desktop != 0 {
                CloseDesktop(self.desktop as _);
            }
            FreeSid(self.sid as _);
            for _ in 0..10 {
                if DeleteAppContainerProfile(self.name.as_ptr()) >= 0 {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
    }
}
fn sid_text(sid: PSID) -> io::Result<String> {
    unsafe {
        let mut raw = null_mut();
        check(Authorization::ConvertSidToStringSidW(sid, &mut raw))?;
        let mut n = 0;
        while *raw.add(n) != 0 {
            n += 1;
        }
        let result = String::from_utf16(std::slice::from_raw_parts(raw, n)).map_err(|_| denied());
        LocalFree(raw.cast());
        result
    }
}
fn token_sid(process: HANDLE, class: TOKEN_INFORMATION_CLASS) -> io::Result<String> {
    unsafe {
        let mut token = null_mut();
        check(OpenProcessToken(process, TOKEN_QUERY, &mut token))?;
        let mut len = 0;
        let mut buf = [0usize; 128];
        let result = check(GetTokenInformation(
            token,
            class,
            buf.as_mut_ptr().cast(),
            size_of_val(&buf) as u32,
            &mut len,
        ));
        CloseHandle(token);
        result?;
        let sid = if class == TokenUser {
            (*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid
        } else if class == TokenAppContainerSid {
            (*buf.as_ptr().cast::<TOKEN_APPCONTAINER_INFORMATION>()).TokenAppContainer
        } else {
            return Err(denied());
        };
        if sid.is_null() {
            return Err(denied());
        }
        sid_text(sid)
    }
}
fn new_desktop(name: &[u16], guest: &str) -> io::Result<usize> {
    unsafe {
        let owner = token_sid(GetCurrentProcess(), TokenUser)?;
        let access =
            DESKTOP_CREATEWINDOW | DESKTOP_CREATEMENU | DESKTOP_READOBJECTS | DESKTOP_WRITEOBJECTS;
        let acl = wide(&format!(
            "D:P(A;;GA;;;{owner})(A;;0x{access:x};;;{guest})S:(ML;;NW;;;LW)"
        ));
        let mut descriptor = null_mut();
        check(
            Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW(
                acl.as_ptr(),
                Authorization::SDDL_REVISION_1,
                &mut descriptor,
                null_mut(),
            ),
        )?;
        let attr = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let desktop = CreateDesktopW(name.as_ptr(), null(), null(), 0, access, &attr);
        let result = if desktop.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(desktop as usize)
        };
        LocalFree(descriptor);
        result
    }
}

impl Container {
    fn owns(&self, pid: u32) -> bool {
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if process.is_null() {
                return false;
            }
            let mut in_job = 0;
            let matches = IsProcessInJob(process, self.job as _, &mut in_job) != 0
                && in_job != 0
                && token_sid(process, TokenAppContainerSid)
                    .is_ok_and(|s| sid_text(self.sid as _).is_ok_and(|expected| expected == s));
            CloseHandle(process);
            matches
        }
    }
    fn find_window(&self, expected: Option<(usize, u32)>) -> Option<(usize, u32)> {
        struct Search<'a> {
            container: &'a Container,
            expected: Option<(usize, u32)>,
            found: Option<(usize, u32)>,
        }
        unsafe extern "system" fn visit(hwnd: HWND, ptr: LPARAM) -> i32 {
            unsafe {
                let s = &mut *(ptr as *mut Search<'_>);
                let mut pid = 0;
                if GetWindowThreadProcessId(hwnd, &mut pid) == 0
                    || IsWindowVisible(hwnd) == 0
                    || IsIconic(hwnd) != 0
                {
                    return 1;
                }
                let pair = (hwnd as usize, pid);
                if s.expected.is_none_or(|e| e == pair) && s.container.owns(pid) {
                    s.found = Some(pair);
                    return 0;
                }
                1
            }
        }
        let mut state = Search {
            container: self,
            expected,
            found: None,
        };
        unsafe {
            EnumDesktopWindows(self.desktop as _, Some(visit), &mut state as *mut _ as _);
        }
        state.found
    }
}
#[derive(Clone)]
pub struct GuestWindow {
    owner: Weak<Container>,
    seat: WorkspaceId,
    hwnd: usize,
    pid: u32,
}
impl GuestWindow {
    fn verify(&self) -> io::Result<Arc<Container>> {
        let c = self.owner.upgrade().ok_or_else(denied)?;
        c.find_window(Some((self.hwnd, self.pid)))
            .ok_or_else(denied)?;
        Ok(c)
    }
    /// Host-side overlay anchor. Never sent to a remote peer.
    pub fn overlay_window(&self) -> io::Result<u64> {
        self.verify()?;
        Ok(self.hwnd as u64)
    }
    pub fn sink(&self) -> io::Result<GuestSink> {
        let _lease = self.verify()?;
        let window = WindowSink::open(self.hwnd as _).map_err(|_| denied())?;
        self.verify()?;
        Ok(GuestSink {
            binding: self.clone(),
            window,
        })
    }
    pub fn title(&self) -> io::Result<String> {
        self.sink()?.window.title().map_err(|_| denied())
    }
    /// PrintWindow can block on guest code. The connection must still expire
    /// and the host must remain able to destroy the job in that case.
    pub fn renderer(self) -> io::Result<impl Fn() -> io::Result<wd_capture::Pixels> + Send> {
        use std::{
            sync::mpsc::{sync_channel, SyncSender},
            time::Duration,
        };
        type Reply = SyncSender<io::Result<wd_capture::Pixels>>;
        let (tx, rx) = sync_channel::<Reply>(1);
        std::thread::Builder::new()
            .name("private-window".into())
            .spawn(move || {
                for reply in rx {
                    let result = (|| {
                        self.verify()?;
                        let pixels = render_client(self.hwnd as _)?;
                        self.verify()?;
                        Ok(pixels)
                    })();
                    if reply.send(result).is_err() {
                        break;
                    }
                }
            })?;
        Ok(move || {
            let (send, recv) = sync_channel(1);
            tx.try_send(send).map_err(|_| io::ErrorKind::BrokenPipe)?;
            recv.recv_timeout(Duration::from_secs(2))
                .map_err(|_| io::ErrorKind::TimedOut)?
        })
    }
}
pub struct GuestSink {
    binding: GuestWindow,
    window: WindowSink,
}
impl SeatSink for GuestSink {
    fn focused(&self, target: &Target) -> bool {
        matches!(target,Target::Workspace(id) if *id==self.binding.seat)
            && self.binding.verify().is_ok()
    }
    fn emit(&mut self, event: wd_input::Input) -> Result<(), wd_input::Error> {
        let _lease = self.binding.verify().map_err(|_| wd_input::Error::Denied)?;
        self.window.emit(event)
    }
}

/// Cooperative GDI rendering from a private desktop. An unresponsive application
/// fails this frame. No screen DC is read, even when the guest draws nothing.
fn render_client(hwnd: HWND) -> io::Result<wd_capture::Pixels> {
    unsafe {
        let mut r = RECT::default();
        check(GetClientRect(hwnd, &mut r))?;
        let (w, h) = (r.right, r.bottom);
        if !(1..=8192).contains(&w) || !(1..=8192).contains(&h) {
            return Err(denied());
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return Err(io::Error::last_os_error());
        }
        let mut bits = null_mut();
        let image = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if image.is_null() {
            let e = io::Error::last_os_error();
            DeleteDC(dc);
            return Err(e);
        }
        let old = SelectObject(dc, image);
        let result = (|| {
            if old.is_null() || bits.is_null() {
                return Err(denied());
            }
            let size = (w * h * 4) as usize;
            bits.cast::<u8>().write_bytes(0, size);
            let mut reply = 0;
            if SendMessageTimeoutW(
                hwnd,
                WM_PRINT,
                dc as _,
                (PRF_CLIENT | PRF_ERASEBKGND | PRF_CHILDREN) as _,
                SMTO_ABORTIFHUNG | SMTO_BLOCK | SMTO_ERRORONEXIT,
                250,
                &mut reply,
            ) == 0
            {
                return Err(io::ErrorKind::TimedOut.into());
            }
            check(GdiFlush())?;
            if std::slice::from_raw_parts(bits.cast::<u8>(), size)
                .iter()
                .all(|b| *b == 0)
            {
                use windows_sys::Win32::Storage::Xps::{PrintWindow, PW_CLIENTONLY};
                check(PrintWindow(hwnd, dc, PW_CLIENTONLY | PW_RENDERFULLCONTENT))?;
                check(GdiFlush())?;
            }
            let bgra = std::slice::from_raw_parts(bits.cast::<u8>(), size).to_vec();
            Ok(wd_capture::Pixels {
                width: w as _,
                height: h as _,
                bgra,
            })
        })();
        if !old.is_null() {
            SelectObject(dc, old);
        }
        DeleteObject(image);
        DeleteDC(dc);
        result
    }
}
#[test]
fn private_desktop_renders_only_its_test_window() {
    // No monitor or user window is captured. This test never switches the
    // interactive desktop and never launches a process or installs a driver.
    let name = wide(&format!("wd-test-{:016x}", rand::random::<u64>()));
    let desktop = std::thread::spawn(move || new_desktop(&name, "S-1-15-2-1"))
        .join()
        .unwrap()
        .unwrap();
    let result = std::thread::spawn(move || unsafe {
        check(SetThreadDesktop(desktop as _))?;
        let hwnd = CreateWindowExW(
            0,
            wide("STATIC").as_ptr(),
            wide("WD test").as_ptr(),
            WS_POPUP | windows_sys::Win32::System::SystemServices::SS_WHITERECT,
            0,
            0,
            96,
            72,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        );
        if hwnd.is_null() {
            return Err(io::Error::last_os_error());
        }
        let mut audio = wd_audio::WindowWatch::open(hwnd as u64)?;
        assert_eq!(audio.pid, std::process::id());
        assert!(audio.live());
        let frame = render_client(hwnd);
        check(DestroyWindow(hwnd))?;
        assert!(!audio.live());
        assert!(render_client(hwnd).is_err());
        frame
    })
    .join();
    unsafe {
        check(CloseDesktop(desktop as _)).unwrap();
    }
    let pixels = result.unwrap().unwrap();
    assert_eq!((pixels.width, pixels.height), (96, 72));
    assert!(
        pixels.valid()
            && pixels
                .bgra
                .as_chunks::<4>()
                .0
                .iter()
                .any(|p| p[..3] == [255, 255, 255])
    );
}
#[test]
fn closed_transfer_does_not_block_the_next_move() {
    let mut transfer = WindowTransfer {
        saved: Some((0, 0, WINDOWPLACEMENT::default(), 0)),
    };
    assert!(transfer.restore().is_err());
    assert!(transfer.saved.is_none());
}

// Evaluate synthetic descriptors only. No user files or token impersonation.
#[cfg(test)]
fn check_private_acl(container: &Container, pid: u32) -> io::Result<()> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let process = OwnedHandle::from_raw_handle(handle);
        let mut token = null_mut();
        check(OpenProcessToken(
            process.as_raw_handle(),
            TOKEN_DUPLICATE | TOKEN_QUERY,
            &mut token,
        ))?;
        let token = OwnedHandle::from_raw_handle(token);
        let mut client = null_mut();
        check(DuplicateToken(
            token.as_raw_handle(),
            SecurityIdentification,
            &mut client,
        ))?;
        let client = OwnedHandle::from_raw_handle(client);
        let owner = token_sid(GetCurrentProcess(), TokenUser)?;
        let guest = sid_text(container.sid as _)?;
        let read_data = 1;
        for (extra, expected) in [
            (String::new(), false),
            (format!("(A;;0x1;;;{guest})"), true),
        ] {
            let acl = wide(&format!("O:{owner}G:SYD:P(A;;0x1;;;{owner}){extra}"));
            let mut descriptor = null_mut();
            check(
                Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    acl.as_ptr(),
                    Authorization::SDDL_REVISION_1,
                    &mut descriptor,
                    null_mut(),
                ),
            )?;
            let mut privileges = [0usize; 128];
            let mut size = size_of_val(&privileges) as u32;
            let (mut granted, mut status) = (0, 0);
            let result = check(AccessCheck(
                descriptor,
                client.as_raw_handle(),
                read_data,
                &GENERIC_MAPPING::default(),
                privileges.as_mut_ptr().cast(),
                &mut size,
                &mut granted,
                &mut status,
            ));
            LocalFree(descriptor);
            result?;
            assert_eq!(status != 0, expected);
            assert_eq!(granted & read_data != 0, expected);
        }
    }
    Ok(())
}
#[test]
#[ignore = "adds two temporary monitors on a Windows desktop with Parsec VDD"]
fn two_virtual_monitors() -> io::Result<()> {
    let profile = VideoProfile {
        width: 1280,
        height: 720,
        fps: 60,
        codec: wd_protocol::Codec::H264,
        max_kbps: 6000,
        adaptive: true,
    };
    let before = monitors()?.len();
    let mut first = Native::create(DisplayBackend::IddCx, profile.clone(), "test-2".into())?;
    let initial = first.source()?;
    let mut second = Native::create(DisplayBackend::IddCx, profile, "test-3".into())?;
    assert_ne!(first.source()?, second.source()?);
    assert_eq!(monitors()?.len(), before + 2);
    eprintln!(
        "First monitor handle changed: {}",
        initial != first.source()?
    );
    let monitor = first.source()?;
    let other = second.source()?;
    let mut sink = wd_input::DesktopSink::virtual_display(2, monitor).map_err(|_| denied())?;
    assert!(sink.focused(&Target::VirtualDisplay(2)));
    assert!(!sink.focused(&Target::VirtualDisplay(3)));
    assert!(!sink.focused(&Target::Physical(monitor)));
    let mut original = POINT::default();
    check(unsafe { GetCursorPos(&mut original) })?;
    sink.emit(wd_input::Input::DesktopPointer {
        x: 16384,
        y: 32768,
        buttons: 0,
    })
    .map_err(|_| denied())?;
    let position = wd_input::DesktopSink::cursor(monitor);
    let outside = wd_input::DesktopSink::cursor(other);
    check(unsafe { SetCursorPos(original.x, original.y) })?;
    let (x, y) = position.ok_or_else(|| io::Error::other("No cursor on screen 2"))?;
    eprintln!("Cursor on screen 2: {x:.5}, {y:.5}");
    assert!((x - 0.25).abs() < 0.002 && (y - 0.5).abs() < 0.002);
    assert_eq!(outside, None);
    first.stop()?;
    for _ in 0..50 {
        if monitors()?.len() == before + 1 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    second.source()?;
    second.stop()?;
    for _ in 0..50 {
        if monitors()?.len() == before {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    Err(io::Error::other("Display cleanup timed out"))
}

/// Exercise WGC and the current monitor without persisting or transmitting any pixels.
#[test]
#[ignore = "requires an interactive Windows desktop and captures local frames in memory"]
fn interactive_capture_smoke() -> io::Result<()> {
    use wd_capture::{Capture, Desktop};
    let mut capture = Desktop::default();
    let display = monitors()?.into_iter().next().ok_or_else(denied)?;
    capture.start(Target::Physical(display as u64))?;
    assert!(capture.next_frame()?.surface.valid());
    capture.stop();
    // Only the synthetic window is shared in the second part.
    let window = unsafe {
        CreateWindowExW(
            WS_EX_NOACTIVATE,
            wide("STATIC").as_ptr(),
            wide("World Desktop capture test").as_ptr(),
            WS_POPUP | WS_VISIBLE | windows_sys::Win32::System::SystemServices::SS_WHITERECT,
            20,
            20,
            320,
            200,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        )
    };
    if window.is_null() {
        return Err(io::Error::last_os_error());
    }
    let frame = capture
        .start(Target::Window(window as u64))
        .and_then(|_| capture.next_frame());
    unsafe {
        check(DestroyWindow(window))?;
    }
    let pixels = frame?.surface;
    assert!(pixels.valid() && pixels.width <= 640 && pixels.height <= 400);
    assert!(capture.next_frame().is_err());
    capture.stop();
    Ok(())
}

/// Opt in on a desktop Windows runner with profile creation available.
/// This uses a transient no-capability profile and a Windows system dialog.
/// Job and profile cleanup run on success and on a failed assertion alike.
#[test]
#[ignore = "requires an interactive Windows logon and creates a temporary AppContainer profile"]
fn isolated_process_window() -> io::Result<()> {
    let label = format!("wd-test-{:016x}", rand::random::<u64>());
    let container = Arc::new(
        Container::new(&label).map_err(|e| io::Error::other(format!("create profile: {e}")))?,
    );
    let executable = std::path::PathBuf::from(std::env::var_os("SystemRoot").ok_or_else(denied)?)
        .join("System32")
        .join("winver.exe");
    container
        .launch(&executable)
        .map_err(|e| io::Error::other(format!("isolated launch: {e}")))?;
    let end = std::time::Instant::now() + std::time::Duration::from_secs(8);
    let (hwnd, pid) = loop {
        if let Some(window) = container.find_window(None) {
            break window;
        }
        if std::time::Instant::now() >= end {
            return Err(io::Error::other("no verified private window"));
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    };
    assert!(container.owns(pid));
    check_private_acl(&container, pid)?;
    assert!(!container.owns(std::process::id()));
    let seat = WorkspaceId([4; 16]);
    let binding = GuestWindow {
        owner: Arc::downgrade(&container),
        seat,
        hwnd,
        pid,
    };
    let sink = binding.sink()?;
    assert!(sink.focused(&Target::Workspace(seat)));
    assert!(!sink.focused(&Target::Window(hwnd as _)));
    assert!(!sink.focused(&Target::Workspace(WorkspaceId([3; 16]))));
    let render = binding.renderer()?;
    loop {
        let frame = render()?;
        assert!(frame.valid());
        if frame.bgra.iter().any(|b| *b != 0) {
            break;
        }
        if std::time::Instant::now() >= end {
            return Err(io::Error::other("no visible pixels in private window"));
        }
        std::thread::sleep(std::time::Duration::from_millis(80));
    }
    drop(container);
    assert!(render().is_err());
    Ok(())
}
