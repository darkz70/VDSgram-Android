//! The exported methods the host calls.
//!
//! Names follow `org.vdsgram.engine.VdsgramEngine`, so `System.loadLibrary`
//! finds them without a registration call. A handle is a leaked
//! `Arc<Engine>`; the host releases it with `nativeClose`.
//!
//! `nativeOpen` also receives the two callbacks of the host: a
//! `RequestCallback` for answers and a `StateCallback` for connection changes.

use std::sync::Arc;

use jni::objects::{GlobalRef, JClass, JObject, JString};
use jni::sys::{jboolean, jint, jlong, jstring};
use jni::JNIEnv;

use crate::engine::{parse_config, Engine, JavaCallbacks};
use vdsgram_telegram::Settings;

fn global(env: &mut JNIEnv, object: &JObject) -> Option<GlobalRef> {
    env.new_global_ref(object).ok()
}

fn engine(handle: jlong) -> Option<&'static Arc<Engine>> {
    if handle == 0 {
        return None;
    }
    Some(unsafe { &*(handle as *const Arc<Engine>) })
}

/// Opens a session; return 0 when the configuration or the callbacks are unusable.
#[no_mangle]
pub extern "system" fn Java_org_vdsgram_engine_VdsgramEngine_nativeOpen(
    mut env: JNIEnv,
    _class: JClass,
    config: JString,
    complete: JObject,
    state: JObject,
) -> jlong {
    let Ok(text) = env.get_string(&config) else { return 0 };
    let text: String = text.into();
    let Some((api_id, api_hash, data_dir)) = parse_config(&text) else { return 0 };
    let Ok(vm) = env.get_java_vm() else { return 0 };
    let (Some(complete), Some(state)) = (global(&mut env, &complete), global(&mut env, &state)) else {
        return 0;
    };
    let callbacks = Arc::new(JavaCallbacks { vm, complete, state });
    let settings = Settings {
        api_id,
        api_hash,
        session_path: std::path::Path::new(&data_dir).join("vdsgram-engine.session"),
    };
    match Engine::start(settings, callbacks) {
        Ok(engine) => Arc::into_raw(Arc::new(engine)) as jlong,
        Err(_) => 0,
    }
}

#[no_mangle]
pub extern "system" fn Java_org_vdsgram_engine_VdsgramEngine_nativeHasAuthKey(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jboolean {
    engine(handle).map(|engine| engine.has_auth_key() as jboolean).unwrap_or(0)
}

#[no_mangle]
pub extern "system" fn Java_org_vdsgram_engine_VdsgramEngine_nativeSend(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    token: jint,
    body: jni::objects::JByteArray,
) -> jboolean {
    let Some(engine) = engine(handle) else { return 0 };
    let Ok(bytes) = env.convert_byte_array(&body) else { return 0 };
    engine.submit(token, bytes) as jboolean
}

#[no_mangle]
pub extern "system" fn Java_org_vdsgram_engine_VdsgramEngine_nativeCancel(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
    token: jint,
) {
    if let Some(engine) = engine(handle) {
        engine.cancel(token);
    }
}

#[no_mangle]
pub extern "system" fn Java_org_vdsgram_engine_VdsgramEngine_nativeMessageId(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jlong {
    engine(handle).map(|engine| engine.next_message_id()).unwrap_or(0)
}

#[no_mangle]
pub extern "system" fn Java_org_vdsgram_engine_VdsgramEngine_nativeClose(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
) {
    if handle == 0 {
        return;
    }
    let boxed = unsafe { Box::from_raw(handle as *mut Arc<Engine>) };
    if let Ok(engine) = Arc::try_unwrap(boxed) {
        engine.close();
    }
}

/// The engine version, for the host's about screen and for bug reports.
#[no_mangle]
pub extern "system" fn Java_org_vdsgram_engine_VdsgramEngine_nativeVersion(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    env.new_string(crate::VERSION)
        .map(|string| string.into_raw())
        .unwrap_or(std::ptr::null_mut())
}
