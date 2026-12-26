use super::*;
use jni::{
    objects::{GlobalRef, JByteArray, JObject, JValue},
    JNIEnv, JavaVM,
};
use std::sync::OnceLock;
static ANDROID: OnceLock<(JavaVM, GlobalRef)> = OnceLock::new();
#[no_mangle]
pub extern "system" fn Java_world_desktop_DeviceVault_install(env: JNIEnv, obj: JObject) -> u8 {
    let (Ok(vm), Ok(global)) = (env.get_java_vm(), env.new_global_ref(obj)) else {
        return 0;
    };
    ANDROID.get_or_init(|| (vm, global));
    1
}
#[derive(Default)]
pub struct SystemVault;
fn access<T>(op: impl FnOnce(&mut JNIEnv, &JObject) -> jni::errors::Result<T>) -> Result<T, Error> {
    let (vm, obj) = ANDROID.get().ok_or(Error::Unavailable)?;
    let mut env = vm.attach_current_thread().map_err(|_| Error::Unavailable)?;
    env.with_local_frame(8, |e| op(e, obj.as_obj()))
        .map_err(|_| {
            let _ = env.exception_clear();
            Error::Unavailable
        })
}
impl Vault for SystemVault {
    fn load(&self, name: &str) -> Result<Option<Secret>, Error> {
        access(|env, obj| {
            let k = env.new_string(name)?;
            let b = env
                .call_method(obj, "load", "(Ljava/lang/String;)[B", &[JValue::Object(&k)])?
                .l()?;
            if b.is_null() {
                Ok(None)
            } else {
                Ok(Some(Secret::new(
                    env.convert_byte_array(JByteArray::from(b))?,
                )))
            }
        })
    }
    fn save(&mut self, name: &str, data: &[u8]) -> Result<(), Error> {
        access(|env, obj| {
            let k = env.new_string(name)?;
            let b = env.byte_array_from_slice(data)?;
            env.call_method(
                obj,
                "save",
                "(Ljava/lang/String;[B)V",
                &[JValue::Object(&k), JValue::Object(&b)],
            )?;
            Ok(())
        })
    }
}
