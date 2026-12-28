//! C ABI over the Loki 3D engine, for its Kotlin Multiplatform front end.
//!
//! The same six functions as every Loki app's (`loki-text/loki-text/ffi` in AppThere/loki-text, and the KMP
//! playbook's §4 there), so Loki Kit's engine binding works unchanged:
//!
//! * [`loki_session_new`] / [`loki_session_free`]: an in-process editing session.
//! * [`loki_call`]: `method` + JSON `params` in, `{"ok":true,"result":…}` or `{"ok":false,"error":"…"}` out (free
//!   with [`loki_string_free`]). The methods are [`l3d_engine::Session::call`]'s, plus the kit's `loki.*` ones below.
//! * [`loki_render_page`]: always null. Loki 3D's view is a wgpu viewport, not a page bitmap; the viewport and pen
//!   functions the plan describes are added beside these in phase 0.
//!
//! Front-end-only methods, prefixed `loki.`:
//!
//! * `loki.commandState`: `{"disabled": {id: reason}, "on": [id, …], "toggles": []}`.
//! * `loki.uiRequests`: what commands asked the front end to do since the last call. None do yet, so `[]`.
//!
//! Never crash: every entry point catches panics and reports them as errors; null and non-UTF-8 arguments are
//! errors, not undefined behaviour. The one `unsafe` area is this file's pointer handling.

use std::ffi::{CStr, CString, c_char};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;

use l3d_engine::Session;
use serde_json::{Map, Value, json};

/// Opaque to C. One per open window.
pub struct LokiSession {
    inner: Session,
}

fn reply(v: Value) -> *mut c_char {
    // JSON text never contains NUL, but fall back to a fixed error rather than panic.
    CString::new(v.to_string()).or_else(|_| CString::new(r#"{"ok":false,"error":"reply contained NUL"}"#)).map_or(ptr::null_mut(), CString::into_raw)
}

fn err(msg: impl Into<String>) -> *mut c_char {
    reply(json!({"ok": false, "error": msg.into()}))
}

/// Borrow a C string as UTF-8. `None` for null or invalid UTF-8.
///
/// # Safety
/// `p` is null or points to a NUL-terminated string valid for the call.
unsafe fn str_arg<'a>(p: *const c_char) -> Option<&'a str> {
    if p.is_null() {
        return None;
    }
    // SAFETY: non-null and NUL-terminated per the caller's contract.
    unsafe { CStr::from_ptr(p) }.to_str().ok()
}

/// `{"disabled": {id: reason}, "on": [], "toggles": []}`, from the engine's own enabled checks. No command is a
/// toggle yet.
fn command_state(session: &mut Session) -> Result<Value, String> {
    let list = session.call("engine.commands", &json!({}))?;
    let mut disabled = Map::new();
    for c in list.as_array().into_iter().flatten() {
        let Some(id) = c.get("id").and_then(Value::as_str) else { continue };
        if c.get("enabled").and_then(Value::as_bool) == Some(false) {
            let why = c.get("disabled_reason").and_then(Value::as_str).unwrap_or("not available now");
            disabled.insert(id.to_owned(), json!(why));
        }
    }
    Ok(json!({"disabled": disabled, "on": [], "toggles": []}))
}

/// Create a session. Free with [`loki_session_free`]. Null on failure.
#[unsafe(no_mangle)]
pub extern "C" fn loki_session_new() -> *mut LokiSession {
    catch_unwind(|| Box::into_raw(Box::new(LokiSession { inner: Session::new() }))).unwrap_or(ptr::null_mut())
}

/// Free a session. Null is ignored. The pointer must not be used afterwards.
///
/// # Safety
/// `s` is null or came from [`loki_session_new`] and has not been freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn loki_session_free(s: *mut LokiSession) {
    if s.is_null() {
        return;
    }
    // SAFETY: from `Box::into_raw` in `loki_session_new`, freed once (caller's contract).
    let b = unsafe { Box::from_raw(s) };
    drop(catch_unwind(AssertUnwindSafe(move || drop(b))));
}

/// Call a control-protocol method (`engine.execute`, `engine.commands`, …) or a `loki.*` method. `params_json` may
/// be null for `{}`. Returns a JSON string to free with [`loki_string_free`]; null only if allocation failed.
///
/// # Safety
/// `s` came from [`loki_session_new`] and is not used concurrently; `method` and `params_json` are null or
/// NUL-terminated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn loki_call(s: *mut LokiSession, method: *const c_char, params_json: *const c_char) -> *mut c_char {
    // SAFETY: caller's contract.
    let (Some(session), Some(method)) = (unsafe { s.as_mut() }, unsafe { str_arg(method) }) else {
        return err("null session or method");
    };
    // SAFETY: caller's contract.
    let params = match unsafe { str_arg(params_json) } {
        None if params_json.is_null() => json!({}),
        None => return err("params are not UTF-8"),
        Some(t) => match serde_json::from_str::<Value>(t) {
            Ok(v) => v,
            Err(e) => return err(format!("bad params JSON: {e}")),
        },
    };
    let inner = &mut session.inner;
    let out = catch_unwind(AssertUnwindSafe(|| match method {
        "loki.commandState" => command_state(inner),
        "loki.uiRequests" => Ok(json!([])),
        _ => inner.call(method, &params),
    }));
    match out {
        Ok(Ok(result)) => reply(json!({"ok": true, "result": result})),
        Ok(Err(e)) => err(e),
        Err(_) => err("internal error (panic caught)"),
    }
}

/// Free a string returned by [`loki_call`]. Null is ignored.
///
/// # Safety
/// `p` is null or came from [`loki_call`] and has not been freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn loki_string_free(p: *mut c_char) {
    if !p.is_null() {
        // SAFETY: from `CString::into_raw` in `reply`, freed once.
        drop(unsafe { CString::from_raw(p) });
    }
}

/// Always null: Loki 3D draws its view with wgpu into a surface the front end places, not as page bitmaps. Kept so
/// the kit's binding finds every symbol it expects; the out-pointers are left untouched.
#[unsafe(no_mangle)]
pub extern "C" fn loki_render_page(_s: *mut LokiSession, _page: u32, _scale: f32, _width: *mut u32, _height: *mut u32, _pages: *mut u32) -> *mut u8 {
    ptr::null_mut()
}

/// Free a buffer from [`loki_render_page`], which hands out none yet. Null is ignored.
///
/// # Safety
/// `p`/`len` are exactly what [`loki_render_page`] returned, and not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn loki_buffer_free(p: *mut u8, len: usize) {
    if !p.is_null() {
        // SAFETY: a boxed slice of exactly `len` bytes, the only kind of buffer this library hands out.
        drop(unsafe { Box::from_raw(ptr::slice_from_raw_parts_mut(p, len)) });
    }
}

#[cfg(test)]
mod tests;
