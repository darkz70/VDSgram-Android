//! The JNI surface: six functions for `org.vdsgram.bridge.VdsgramNative`.
//!
//! The bindings are written by hand. The crate has no dependencies beyond
//! the workspace, and the handful of functions that are needed are
//! declared here against the function table of `JNIEnv`.
//!
//! Every function is safe to call at any time: an unknown handle or
//! malformed input gives a zero or a null reference, never an exception
//! and never a crash. Strings cross the boundary as UTF-16, the encoding
//! Java strings really use, so emoji and other supplementary characters
//! survive the trip.

#![allow(unsafe_code)]
#![allow(non_camel_case_types)]

use std::ffi::c_void;
use std::ptr;
use std::time::Duration;

use vdsgram_ui::json::Json;

use crate::config::Config;
use crate::session::{self, Job};

pub type jint = i32;
pub type jlong = i64;
pub type jboolean = u8;
pub type jsize = i32;
pub type jchar = u16;
pub type jobject = *mut c_void;
pub type jstring = jobject;

/// The version of JNI the library asks for.
pub const JNI_VERSION_1_6: jint = 0x0001_0006;

/// The JNI environment: a pointer to the function table.
#[repr(C)]
pub struct JniEnv {
    pub(crate) functions: *const *const c_void,
}

// The indices of the functions that are used, as in `jni.h`:
// `JNINativeInterface_` starts with four reserved slots and `GetVersion`.
const NEW_STRING: usize = 163;
const GET_STRING_LENGTH: usize = 164;
const GET_STRING_CHARS: usize = 165;
const RELEASE_STRING_CHARS: usize = 166;

type NewString = unsafe extern "C" fn(*mut JniEnv, *const jchar, jsize) -> jstring;
type GetStringLength = unsafe extern "C" fn(*mut JniEnv, jstring) -> jsize;
type GetStringChars = unsafe extern "C" fn(*mut JniEnv, jstring, *mut jboolean) -> *const jchar;
type ReleaseStringChars = unsafe extern "C" fn(*mut JniEnv, jstring, *const jchar);

/// Something to point at when a string is empty.
static EMPTY: [jchar; 1] = [0];

impl JniEnv {
    /// The function at `index` of the table.
    ///
    /// # Safety
    ///
    /// `index` must name a function of the JNI table whose signature is
    /// `T`, and the environment must be a live one.
    unsafe fn function<T: Copy>(&self, index: usize) -> T {
        std::mem::transmute_copy(&*self.functions.add(index))
    }
}

/// Reads a Java string.
///
/// # Safety
///
/// `env` must be a live environment and `text` a reference to a string.
pub unsafe fn read_string(env: *mut JniEnv, text: jstring) -> Option<String> {
    if env.is_null() || text.is_null() {
        return None;
    }
    let table = &*env;
    let length = table.function::<GetStringLength>(GET_STRING_LENGTH)(env, text);
    if length < 0 {
        return None;
    }
    let chars =
        table.function::<GetStringChars>(GET_STRING_CHARS)(env, text, ptr::null_mut());
    if chars.is_null() {
        return None;
    }
    let units = std::slice::from_raw_parts(chars, length as usize);
    let owned = String::from_utf16_lossy(units);
    table.function::<ReleaseStringChars>(RELEASE_STRING_CHARS)(env, text, chars);
    Some(owned)
}

/// Makes a Java string.
///
/// # Safety
///
/// `env` must be a live environment.
pub unsafe fn make_string(env: *mut JniEnv, text: &str) -> jstring {
    if env.is_null() {
        return ptr::null_mut();
    }
    let units: Vec<jchar> = text.encode_utf16().collect();
    let (chars, length) = if units.is_empty() {
        (EMPTY.as_ptr(), 0)
    } else {
        (units.as_ptr(), units.len() as jsize)
    };
    let table = &*env;
    table.function::<NewString>(NEW_STRING)(env, chars, length)
}

/// `long nativeOpen(String configJson)`: starts a session and returns its
/// handle, or 0 when the configuration is not usable.
#[no_mangle]
pub unsafe extern "C" fn Java_org_vdsgram_bridge_VdsgramNative_nativeOpen(
    env: *mut JniEnv,
    _class: jobject,
    config: jstring,
) -> jlong {
    let Some(text) = read_string(env, config) else { return 0 };
    let backend = Json::parse(&text).ok().and_then(|json| json.get("backend").and_then(|v| v.as_str()).map(str::to_owned));
    let opened = Config::from_json(&text).and_then(|config| match backend.as_deref() {
        None | Some("legacy") => session::open(&config),
        Some("grammers") => session::open_grammers(&config),
        Some(_) => Err("unknown backend".into()),
    });
    match opened {
        Ok(handle) => handle,
        Err(_) => 0,
    }
}

/// `boolean nativeAction(long handle, String actionJson)`: posts an action
/// of the user. Returns whether it was queued.
#[no_mangle]
pub unsafe extern "C" fn Java_org_vdsgram_bridge_VdsgramNative_nativeAction(
    env: *mut JniEnv,
    _class: jobject,
    handle: jlong,
    action: jstring,
) -> jboolean {
    let Some(text) = read_string(env, action) else { return 0 };
    let Some(jobs) = session::sender(handle) else { return 0 };
    match jobs.send(Job::Action(text)) {
        Ok(()) => 1,
        Err(_) => 0,
    }
}

/// `String nativeView(long handle)`: the view tree of the screen, as JSON.
#[no_mangle]
pub unsafe extern "C" fn Java_org_vdsgram_bridge_VdsgramNative_nativeView(
    env: *mut JniEnv,
    _class: jobject,
    handle: jlong,
) -> jstring {
    match session::shared(handle) {
        Some(shared) => make_string(env, &shared.view_json()),
        None => ptr::null_mut(),
    }
}

/// `String nativePoll(long handle, int timeoutMs)`: waits for a change and
/// returns `{"revision":N,"events":[...]}`, or null for an unknown handle.
#[no_mangle]
pub unsafe extern "C" fn Java_org_vdsgram_bridge_VdsgramNative_nativePoll(
    env: *mut JniEnv,
    _class: jobject,
    handle: jlong,
    timeout_ms: jint,
) -> jstring {
    let Some(shared) = session::shared(handle) else { return ptr::null_mut() };
    let timeout = Duration::from_millis(timeout_ms.clamp(0, 60_000) as u64);
    let (revision, events) = shared.wait(timeout);
    let events: Vec<Json> =
        events.iter().filter_map(|text| Json::parse(text).ok()).collect();
    let json = Json::Object(vec![
        ("revision".to_string(), Json::Int(revision as i64)),
        ("events".to_string(), Json::Array(events)),
    ]);
    make_string(env, &json.to_string())
}

/// `void nativeClose(long handle)`: stops a session.
#[no_mangle]
pub unsafe extern "C" fn Java_org_vdsgram_bridge_VdsgramNative_nativeClose(
    _env: *mut JniEnv,
    _class: jobject,
    handle: jlong,
) {
    session::close(handle);
}

/// Called by the runtime when the library is loaded.
#[no_mangle]
pub extern "C" fn JNI_OnLoad(_vm: *mut c_void, _reserved: *mut c_void) -> jint {
    JNI_VERSION_1_6
}
