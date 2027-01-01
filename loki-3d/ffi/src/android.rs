//! Android's window surfaces: JNI functions that hand a `SurfaceView`'s `Surface` to a 3D view, so the engine draws
//! straight onto it with [`crate::l3d_viewport_present`], and take it back before Android destroys it.
//!
//! The Kotlin side is `AndroidViewSurface` in the app's androidMain. Every function catches panics; a failure answers
//! −1 and leaves the view handing back frames through [`crate::l3d_viewport_frame`], as on the desktop.

use std::collections::HashMap;
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::NonNull;
use std::sync::{Mutex, OnceLock, PoisonError};

use l3d_engine::render::{Gpu, wgpu};
use wgpu::rwh::{AndroidDisplayHandle, AndroidNdkWindowHandle, RawDisplayHandle, RawWindowHandle};

#[link(name = "android")]
unsafe extern "C" {
    /// Takes a reference on the native window behind a `android.view.Surface`; null if it has none.
    fn ANativeWindow_fromSurface(env: *mut c_void, surface: *mut c_void) -> *mut c_void;
    fn ANativeWindow_release(window: *mut c_void);
}

/// The native window each view draws on, by view id, held until the surface made on it is dropped. Stored as an
/// address, because a raw pointer can't sit in a static.
fn windows() -> &'static Mutex<HashMap<u64, usize>> {
    static WINDOWS: OnceLock<Mutex<HashMap<u64, usize>>> = OnceLock::new();
    WINDOWS.get_or_init(Default::default)
}

/// Drops view `view`'s surface, then lets its native window go, in that order: the surface must not outlive it.
fn release(view: u64) {
    drop(l3d_engine::viewport::detach_surface(view));
    let window = windows().lock().unwrap_or_else(PoisonError::into_inner).remove(&view);
    if let Some(window) = window {
        // SAFETY: an address from `ANativeWindow_fromSurface` in `attach`, whose reference is released once, here,
        // after the wgpu surface made on it was dropped.
        unsafe { ANativeWindow_release(window as *mut c_void) };
    }
}

fn attach(env: *mut c_void, surface: *mut c_void, view: u64) -> Result<(), String> {
    release(view);
    if env.is_null() || surface.is_null() {
        return Err("no surface".to_owned());
    }
    // SAFETY: `env` is the calling thread's JNIEnv and `surface` a live `android.view.Surface` reference, both from
    // the JVM for the length of this call.
    let window = unsafe { ANativeWindow_fromSurface(env, surface) };
    let Some(handle) = NonNull::new(window) else { return Err("the surface has no native window".to_owned()) };
    let made = Gpu::shared().and_then(|gpu| {
        let target = wgpu::SurfaceTargetUnsafe::RawHandle {
            raw_display_handle: Some(RawDisplayHandle::Android(AndroidDisplayHandle::new())),
            raw_window_handle: RawWindowHandle::AndroidNdk(AndroidNdkWindowHandle::new(handle)),
        };
        // SAFETY: the window stays valid until `release`, which drops the surface first and only then the window's
        // reference.
        unsafe { gpu.instance.create_surface_unsafe(target) }.map_err(|e| format!("the window's surface could not be made: {e}"))
    });
    let surface = match made {
        Ok(s) => s,
        Err(e) => {
            // SAFETY: the reference taken above, released once since no surface was made on it.
            unsafe { ANativeWindow_release(window) };
            return Err(e);
        }
    };
    windows().lock().unwrap_or_else(PoisonError::into_inner).insert(view, window as usize);
    if let Err(e) = l3d_engine::viewport::attach_surface(view, surface) {
        // The surface was dropped inside; now the window can go.
        release(view);
        return Err(e);
    }
    Ok(())
}

/// `AndroidViewSurface.attach(surface, view)`: draws 3D view `view` onto `surface` from now on. 0 when it will, −1
/// when it can't (the view goes on handing back frames).
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_appthere_loki_l3d_AndroidViewSurface_attach(
    env: *mut c_void,
    _this: *mut c_void,
    surface: *mut c_void,
    view: i64,
) -> i32 {
    let Ok(view) = u64::try_from(view) else { return -1 };
    match catch_unwind(AssertUnwindSafe(|| attach(env, surface, view))) {
        Ok(Ok(())) => 0,
        _ => -1,
    }
}

/// `AndroidViewSurface.detach(view)`: stops drawing 3D view `view` on its surface and lets the surface's window go.
/// Called from `surfaceDestroyed`, before Android destroys the surface.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_appthere_loki_l3d_AndroidViewSurface_detach(_env: *mut c_void, _this: *mut c_void, view: i64) {
    if let Ok(view) = u64::try_from(view) {
        drop(catch_unwind(|| release(view)));
    }
}
