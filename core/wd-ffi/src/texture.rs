//! Synchronous native presentation on the client worker. The runner owns the
//! texture and must consume borrowed data before returning. Negative = fallback.
use std::sync::RwLock;
use wd_protocol::{Codec, SessionId, VideoProfile};

type Submit = extern "C" fn(*const u8, u32, u32, u32, *const u8, usize) -> i64;
static SUBMIT: RwLock<Option<Submit>> = RwLock::new(None);

// A null callback is a teardown barrier for all in-flight presentations.
#[no_mangle]
pub extern "C" fn wd_texture_submit(callback: Option<Submit>) {
    if let Ok(mut slot) = SUBMIT.write() {
        *slot = callback;
    }
}

pub fn present(id: SessionId, p: &VideoProfile, data: &[u8], pixels: bool) -> Option<i64> {
    let kind = if pixels {
        0
    } else {
        match p.codec {
            Codec::H264 => 1,
            Codec::Hevc => 2,
            Codec::Av1 => 3,
        }
    };
    let guard = SUBMIT.read().ok()?;
    let texture = guard.as_ref()?(
        id.0.as_ptr(),
        kind,
        p.width,
        p.height,
        data.as_ptr(),
        data.len(),
    );
    (texture >= 0).then_some(texture)
}
