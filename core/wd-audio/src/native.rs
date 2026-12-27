use crate::{device::Edge, Port};
use std::{ffi::c_void, io, ptr};
type Callback = unsafe extern "C" fn(*mut c_void, *mut f32, u32, bool);
extern "C" {
    fn wd_open(
        kind: u32,
        pid: u32,
        id: *const u16,
        ch: u32,
        callback: Callback,
        ctx: *mut c_void,
        stream: *mut *mut c_void,
    ) -> i32;
    #[cfg(windows)]
    fn wd_period(stream: *mut c_void) -> u32;
    fn wd_poll(stream: *mut c_void) -> i32;
    fn wd_close(stream: *mut c_void);
    #[cfg(target_os = "android")]
    fn wd_delay(stream: *mut c_void) -> u32;
}
// Only the device thread touches the boxed edge. Close synchronously
// quiesces callbacks before releasing it. Buffers belong to the OS.
unsafe extern "C" fn pcm(ctx: *mut c_void, data: *mut f32, frames: u32, input: bool) {
    let edge = &mut *ctx.cast::<Edge>();
    let n = frames as usize * edge.channels;
    if input {
        if data.is_null() {
            let zeros = [0.; 960];
            let mut left = n;
            while left > 0 {
                edge.record(&zeros[..left.min(960)]);
                left = left.saturating_sub(960);
            }
        } else {
            edge.record(std::slice::from_raw_parts(data, n))
        }
    } else {
        edge.render(std::slice::from_raw_parts_mut(data, n))
    }
}
pub(crate) fn check(n: i32) -> io::Result<()> {
    if n == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(n))
    }
}
pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
pub(crate) struct Stream {
    ptr: *mut c_void,
    _edge: Box<Edge>,
    #[cfg(target_os = "android")]
    last: std::time::Instant,
}
impl Stream {
    pub fn open(port: Port, edge: Edge) -> io::Result<Self> {
        let (kind, pid, id) = match port {
            Port::Speakers => (0, 0, String::new()),
            Port::Microphone => (1, 0, String::new()),
            Port::System => (2, 0, String::new()),
            Port::Process(pid) if pid != 0 => (3, pid, String::new()),
            Port::Loopback(id) if !id.is_empty() => (4, 0, id),
            Port::Inject(id) if !id.is_empty() => (5, 0, id),
            _ => return Err(io::ErrorKind::InvalidInput.into()),
        };
        let mut ptr = ptr::null_mut();
        let mut edge = Box::new(edge);
        unsafe {
            check(wd_open(
                kind,
                pid,
                wide(&id).as_ptr(),
                edge.channels as u32,
                pcm,
                ptr::from_mut(&mut *edge).cast(),
                &mut ptr,
            ))?
        }
        Ok(Self {
            ptr,
            _edge: edge,
            #[cfg(target_os = "android")]
            last: std::time::Instant::now(),
        })
    }
    #[cfg(windows)]
    pub fn period(&self) -> usize {
        unsafe { wd_period(self.ptr) as usize }
    }
    pub fn tick(&mut self) -> io::Result<()> {
        #[cfg(target_os = "android")]
        if self.last.elapsed().as_millis() >= 250 {
            self.last = std::time::Instant::now();
            let us = unsafe { wd_delay(self.ptr) };
            if us != 0 {
                use std::sync::atomic::Ordering::Relaxed;
                let old = crate::DEVICE_US.load(Relaxed);
                crate::DEVICE_US.store((old * 3 + us) / 4, Relaxed);
            }
        }
        unsafe { check(wd_poll(self.ptr)) }
    }
}
impl Drop for Stream {
    fn drop(&mut self) {
        unsafe { wd_close(self.ptr) }
    }
}
