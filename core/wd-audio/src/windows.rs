use crate::{
    platform::{check, wide},
    Port,
};
use serde::Deserialize;
use std::{
    collections::HashSet,
    ffi::c_void,
    io,
    sync::{LazyLock, Mutex},
};
extern "C" {
    fn wd_pid(hwnd: u64) -> u32;
    fn wd_endpoint(id: *const u16, mic: bool) -> i32;
    fn wd_bind(pid: u32, sink: *const u16, source: *const u16, result: *mut *mut c_void) -> i32;
    fn wd_unbind(ptr: *mut c_void);
    fn wd_mute(token: *mut *mut c_void) -> i32;
    fn wd_restore(token: *mut c_void) -> i32;
}
pub fn window_pid(hwnd: u64) -> io::Result<u32> {
    let pid = unsafe { wd_pid(hwnd) };
    if pid == 0 {
        return Err(io::ErrorKind::NotFound.into());
    }
    Ok(pid)
}
pub struct WindowWatch {
    hwnd: u64,
    pub pid: u32,
}
impl WindowWatch {
    pub fn open(hwnd: u64) -> io::Result<Self> {
        Ok(Self {
            hwnd,
            pid: window_pid(hwnd)?,
        })
    }
    pub fn live(&mut self) -> bool {
        window_pid(self.hwnd).is_ok_and(|v| v == self.pid)
    }
}
#[derive(Deserialize)]
struct Pair {
    sink: String,
    inject: String,
    source: String,
}
impl Pair {
    fn endpoints(&self) -> [&str; 3] {
        [&self.sink, &self.inject, &self.source]
    }
    fn available(&self, busy: &HashSet<String>) -> bool {
        let ids = self.endpoints().map(str::to_lowercase);
        ids.iter().enumerate().all(|(i, id)| {
            !id.is_empty() && !id.contains('\0') && !ids[..i].contains(id) && !busy.contains(id)
        })
    }
    fn validate(&self) -> io::Result<()> {
        for (i, id) in self.endpoints().iter().enumerate() {
            unsafe { check(wd_endpoint(wide(id).as_ptr(), i == 2))? }
        }
        Ok(())
    }
}
static BUSY: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);
pub struct Cable(Pair);
impl Cable {
    pub fn reserve() -> io::Result<Self> {
        let config = std::env::var("WD_AUDIO_DEVICES").map_err(|_| {
            io::Error::other("WD_AUDIO_DEVICES: no virtual audio endpoints configured")
        })?;
        let pairs: Vec<Pair> = serde_json::from_str(&config)?;
        let mut busy = BUSY.lock().map_err(|_| io::ErrorKind::BrokenPipe)?;
        for p in pairs {
            if !p.available(&busy) || p.validate().is_err() {
                continue;
            }
            busy.extend(p.endpoints().map(str::to_lowercase));
            return Ok(Self(p));
        }
        Err(io::Error::other("No free WASAPI virtual cable pair"))
    }
    pub fn capture(&self) -> Port {
        Port::Loopback(self.0.sink.clone())
    }
    pub fn inject(&self) -> Port {
        Port::Inject(self.0.inject.clone())
    }
    pub fn bind(&self, pid: u32) -> io::Result<Binding> {
        let mut ptr = std::ptr::null_mut();
        unsafe {
            check(wd_bind(
                pid,
                wide(&self.0.sink).as_ptr(),
                wide(&self.0.source).as_ptr(),
                &mut ptr,
            ))?
        }
        Ok(Binding(ptr as usize))
    }
}
impl Drop for Cable {
    fn drop(&mut self) {
        if let Ok(mut busy) = BUSY.lock() {
            for id in self.0.endpoints() {
                busy.remove(&id.to_lowercase());
            }
        }
    }
}
#[test]
fn leases_exclude_other_seats_in_both_directions() {
    let ids = |sink: &str, inject: &str, source: &str| Pair {
        sink: sink.into(),
        inject: inject.into(),
        source: source.into(),
    };
    let first = ids("sink1", "voice1", "mic1");
    let busy = HashSet::from(first.endpoints().map(str::to_lowercase));
    assert!(!ids("SINK1", "voice2", "mic2").available(&busy));
    assert!(!ids("sink2", "VOICE1", "mic2").available(&busy));
    assert!(!ids("sink2", "voice2", "mic1").available(&busy));
    assert!(!ids("sink2", "SINK2", "mic2").available(&busy));
    assert!(ids("sink2", "voice2", "mic2").available(&busy));
}
pub struct Binding(usize);
impl Drop for Binding {
    fn drop(&mut self) {
        unsafe { wd_unbind(self.0 as _) }
    }
}
pub struct LocalMute;
static MUTE: Mutex<(usize, usize)> = Mutex::new((0, 0));
impl LocalMute {
    pub fn acquire() -> io::Result<Self> {
        let mut state = MUTE.lock().map_err(|_| io::ErrorKind::BrokenPipe)?;
        if state.0 == 0 {
            let mut token = std::ptr::null_mut();
            unsafe { check(wd_mute(&mut token))? }
            state.1 = token as usize;
        }
        state.0 += 1;
        Ok(Self)
    }
}
impl Drop for LocalMute {
    fn drop(&mut self) {
        if let Ok(mut state) = MUTE.lock() {
            state.0 -= 1;
            if state.0 == 0 {
                unsafe {
                    wd_restore(std::mem::take(&mut state.1) as *mut c_void);
                }
            }
        }
    }
}
pub fn probe_endpoint(mic: bool) -> io::Result<()> {
    unsafe { check(wd_endpoint(std::ptr::null(), mic)) }
}
