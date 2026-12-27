use crate::engine::{error, ResultOf, RENDER};
use jni::{
    objects::{GlobalRef, JObject, JString, JValue},
    JNIEnv, JavaVM,
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock},
};
use wd_protocol::{SessionId, Telemetry};
#[no_mangle]
pub extern "system" fn Java_world_desktop_SessionService_audioRoute(
    _: JNIEnv,
    _: JObject,
    focus: u8,
    delay: i32,
    reopen: u8,
) {
    wd_audio::focus(focus != 0, delay.max(0) as u32, reopen != 0);
}
static VM: OnceLock<JavaVM> = OnceLock::new();
struct Surface {
    decoder: GlobalRef,
    texture: i64,
    pending: std::collections::VecDeque<Telemetry>,
}
static SURFACES: LazyLock<Mutex<HashMap<SessionId, Surface>>> = LazyLock::new(Default::default);
#[no_mangle]
pub extern "system" fn Java_world_desktop_SurfaceDecoder_bind(
    mut env: JNIEnv,
    obj: JObject,
    session: JString,
    texture: i64,
) -> u8 {
    let Ok(s) = env.get_string(&session) else {
        return 0;
    };
    let Ok(id) = crate::engine::bytes(&s.to_string_lossy()) else {
        return 0;
    };
    drop(s);
    let Ok(mut surfaces) = SURFACES.lock() else {
        return 0;
    };
    if texture < 0 {
        if surfaces
            .get(&SessionId(id))
            .is_some_and(|s| env.is_same_object(&obj, &s.decoder).unwrap_or(false))
        {
            surfaces.remove(&SessionId(id));
        }
        return 1;
    }
    let (Ok(vm), Ok(global)) = (env.get_java_vm(), env.new_global_ref(obj)) else {
        return 0;
    };
    VM.get_or_init(|| vm);
    RENDER.get_or_init(|| present);
    surfaces.insert(
        SessionId(id),
        Surface {
            decoder: global,
            texture,
            pending: Default::default(),
        },
    );
    1
}
fn present(id: SessionId, unit: wd_codec::AccessUnit, stats: &mut Telemetry) -> ResultOf<i64> {
    stats.decode_us = 0;
    stats.render_us = 0;
    let (decoder, texture) = {
        let mut surfaces = SURFACES.lock().map_err(error)?;
        let surface = surfaces.get_mut(&id).ok_or("No output Surface")?;
        if surface.pending.len() >= 64 {
            surface.pending.pop_front();
        }
        surface.pending.push_back(stats.clone());
        (surface.decoder.clone(), surface.texture)
    };
    let mut env = VM
        .get()
        .ok_or("No Java VM")?
        .attach_current_thread()
        .map_err(error)?;
    let result = env.with_local_frame(8, |e| -> jni::errors::Result<bool> {
        let buf = e.byte_array_from_slice(&unit.data)?;
        e.call_method(
            decoder.as_obj(),
            "push",
            "([BJZ)Z",
            &[
                JValue::Object(&buf),
                JValue::Long(unit.sequence as i64),
                JValue::Bool(unit.keyframe as u8),
            ],
        )?
        .z()
    });
    if result.is_err() {
        let _ = env.exception_clear();
    }
    if !result.map_err(error)? {
        return Err("Decoder backpressure".into());
    }
    Ok(texture)
}
#[no_mangle]
pub extern "system" fn Java_world_desktop_SurfaceDecoder_rendered(
    mut env: JNIEnv,
    obj: JObject,
    session: JString,
    sequence: i64,
    decode_us: i64,
    render_us: i64,
) {
    let Ok(s) = env.get_string(&session) else {
        return;
    };
    let Ok(raw) = crate::engine::bytes(&s.to_string_lossy()) else {
        return;
    };
    drop(s);
    let id = SessionId(raw);
    let (Ok(decode), Ok(render)) = (u32::try_from(decode_us), u32::try_from(render_us)) else {
        return;
    };
    let mut stats = {
        let Ok(mut surfaces) = SURFACES.lock() else {
            return;
        };
        let Some(surface) = surfaces.get_mut(&id) else {
            return;
        };
        if !env.is_same_object(&obj, &surface.decoder).unwrap_or(false) {
            return;
        }
        let Some(i) = surface
            .pending
            .iter()
            .position(|s| s.frame == sequence as u64)
        else {
            return;
        };
        let Some(stats) = surface.pending.remove(i) else {
            return;
        };
        stats
    };
    stats.decode_us = decode;
    stats.render_us = render;
    crate::engine::emit_presented(id, &stats)
}
#[no_mangle]
pub extern "system" fn Java_world_desktop_SessionService_stopConnections(_: JNIEnv, _: JObject) {
    crate::engine::stop()
}
use wd_input::{Input, Pen};
use wd_protocol::{GyroProfile, GyroTarget};
fn send_input(env: &mut JNIEnv, id: JString, input: Input) -> u8 {
    let Ok(s) = env.get_string(&id) else { return 0 };
    let Ok(bytes) = crate::engine::bytes(&s.to_string_lossy()) else {
        return 0;
    };
    crate::engine::send(SessionId(bytes), wd_session::Message::Input(input)).is_ok() as u8
}
#[no_mangle]
pub extern "system" fn Java_world_desktop_TabletInput_pen(
    mut env: JNIEnv,
    _: JObject,
    id: JString,
    x: f32,
    y: f32,
    pressure: f32,
    tx: f32,
    ty: f32,
    flags: i32,
) -> u8 {
    let pen = Pen {
        x,
        y,
        pressure,
        tilt: [tx, ty],
        hover: flags & 1 != 0,
        eraser: flags & 2 != 0,
        barrel: flags & 4 != 0,
    };
    if !pen.valid() {
        return 0;
    }
    send_input(&mut env, id, Input::Stylus(pen))
}
#[no_mangle]
pub extern "system" fn Java_world_desktop_TabletInput_motion(
    mut env: JNIEnv,
    _: JObject,
    id: JString,
    sample: jni::objects::JFloatArray,
    controller: u8,
    sensitivity: f32,
    smoothing: f32,
) -> u8 {
    let Ok(n) = env.get_array_length(&sample) else {
        return 0;
    };
    if !matches!(n, 7 | 96) {
        return 0;
    }
    let mut values = [0f32; 96];
    if env
        .get_float_array_region(&sample, 0, &mut values[..n as usize])
        .is_err()
    {
        return 0;
    }
    let msg = if n == 96 {
        Input::Calibrate(values.as_chunks::<3>().0.to_vec())
    } else {
        let target = if controller == 0 {
            GyroTarget::RelativeMouse
        } else {
            GyroTarget::DualShock4
        };
        Input::Sensors {
            rates: [values[0], values[1], values[2]],
            accel: [values[3], values[4], values[5]],
            dt: values[6],
            profile: GyroProfile {
                target,
                sensitivity,
                smoothing,
            },
        }
    };
    send_input(&mut env, id, msg)
}
#[no_mangle]
pub extern "system" fn Java_world_desktop_SessionService_networkChanged(_: JNIEnv, _: JObject) {
    crate::engine::migrate_clients()
}
