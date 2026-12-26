use crate::engine::{error, ResultOf, RENDER};
use jni::{
    objects::{GlobalRef, JObject, JString, JValue},
    JNIEnv, JavaVM,
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock},
    time::Instant,
};
use wd_protocol::{SessionId, Telemetry};
static VM: OnceLock<JavaVM> = OnceLock::new();
static SURFACES: LazyLock<Mutex<HashMap<SessionId, (GlobalRef, i64)>>> =
    LazyLock::new(Default::default);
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
            .is_some_and(|(o, _)| env.is_same_object(&obj, o).unwrap_or(false))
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
    surfaces.insert(SessionId(id), (global, texture));
    1
}
fn present(id: SessionId, unit: wd_codec::AccessUnit, stats: &mut Telemetry) -> ResultOf<i64> {
    let (decoder, texture) = SURFACES
        .lock()
        .map_err(error)?
        .get(&id)
        .cloned()
        .ok_or("No output Surface")?;
    let mut env = VM
        .get()
        .ok_or("No Java VM")?
        .attach_current_thread()
        .map_err(error)?;
    let start = Instant::now();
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
    stats.decode_us = wd_session::micros(start.elapsed());
    if !result.map_err(error)? {
        return Err("Decoder backpressure".into());
    }
    Ok(texture)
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
