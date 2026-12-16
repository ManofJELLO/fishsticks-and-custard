//! whisper.cpp's CPU code for this processor.
//!
//! A release is compiled to run on any 64-bit PC, so the CPU code built into
//! it has no AVX2 and the like, and is about five times slower than it could
//! be. So a release also ships ggml's CPU code compiled for several kinds of
//! processor, each a small library (packaging/cpu-code), and the best one
//! this PC can run takes the built-in one's place. Without them (a build from
//! source, which is made for the PC it's built on) the built-in one stays.

use std::ffi::{CStr, CString};
use std::path::PathBuf;
use std::sync::Once;
use whisper_rs::whisper_rs_sys as sys;

/// Where they are: beside fscd on Windows (where a library's own needs are
/// looked for too), under lib/ elsewhere. `FSC_CPU_CODE` names another
/// folder, for tests.
fn folder() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("FSC_CPU_CODE") {
        return Some(dir.into());
    }
    let exe = std::env::current_exe().ok()?;
    let bin = exe.parent()?;
    Some(if cfg!(windows) { bin.to_path_buf() } else { bin.parent()?.join("lib/fishsticks-and-custard") })
}

/// The library made for this processor (packaging/cpu-code/CMakeLists.txt).
///
/// Chosen here, not by ggml (`ggml_backend_load_all_from_path`): that loads
/// and unloads each one to ask it, and the base library they share aborts
/// when it's loaded a second time.
fn best() -> Option<&'static str> {
    #[cfg(target_arch = "x86_64")]
    {
        let avx2 = is_x86_feature_detected!("avx2")
            && is_x86_feature_detected!("fma")
            && is_x86_feature_detected!("f16c")
            && is_x86_feature_detected!("bmi2");
        if avx2 && is_x86_feature_detected!("avxvnni") {
            return Some("alderlake");
        } else if avx2 {
            return Some("haswell");
        } else if is_x86_feature_detected!("avx") {
            return Some("sandybridge");
        } else if is_x86_feature_detected!("sse4.2") {
            return Some("sse42");
        }
    }
    None
}

/// Use the best CPU code there is, from now on. Before any model is loaded.
pub fn use_best() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let (Some(dir), Some(best)) = (folder(), best()) else { return };
        let name = format!("{}ggml-cpu-{best}{}", std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX);
        let path = dir.join(&name);
        if !path.is_file() {
            return;
        }
        // On Windows only its name, which is looked for beside fscd.exe first:
        // ggml takes a path in the system's old code page, so one with other
        // letters in it (C:\Users\José) wouldn't be found.
        let beside = cfg!(windows) && std::env::var_os("FSC_CPU_CODE").is_none();
        let c_path = if beside { Some(name.as_str()) } else { path.to_str() };
        let Some(c_path) = c_path.and_then(|p| CString::new(p).ok()) else { return };
        // SAFETY: called once, before any model is loaded, so nothing uses
        // the registry or the built-in code yet. ggml checks that the library
        // is of its own version and that this processor can run it.
        let loaded = unsafe {
            let built_in = sys::ggml_backend_reg_by_name(c"CPU".as_ptr());
            let loaded = !sys::ggml_backend_load(c_path.as_ptr()).is_null();
            // whisper.cpp takes the first CPU listed: the built-in one, until
            // it's taken off the list.
            if loaded && !built_in.is_null() {
                sys::ggml_backend_unload(built_in);
            }
            loaded
        };
        if !loaded {
            eprintln!("fsc: {} didn't load: whisper is slow without a GPU", path.display());
        }
    });
}

/// What the CPU code in use was compiled for ("AVX2, FMA"), for the log.
pub fn features() -> String {
    type GetFeatures = unsafe extern "C" fn(sys::ggml_backend_reg_t) -> *mut sys::ggml_backend_feature;
    let mut on = Vec::new();
    // SAFETY: the registry is only read. The function has this type in every
    // ggml backend (ggml_backend_get_features_t), and the list it returns is
    // static and ends with a null name.
    unsafe {
        let reg = sys::ggml_backend_reg_by_name(c"CPU".as_ptr());
        if reg.is_null() {
            return "no CPU code".into();
        }
        let f = sys::ggml_backend_reg_get_proc_address(reg, c"ggml_backend_get_features".as_ptr());
        if f.is_null() {
            return "unknown".into();
        }
        let get = std::mem::transmute::<*mut std::ffi::c_void, GetFeatures>(f);
        let mut p = get(reg);
        while !p.is_null() && !(*p).name.is_null() {
            let name = CStr::from_ptr((*p).name).to_string_lossy();
            if name.starts_with("AVX") || name.starts_with("SSE4") || matches!(&*name, "FMA" | "NEON" | "DOTPROD") {
                on.push(name.into_owned());
            }
            p = p.add(1);
        }
    }
    if on.is_empty() { "no AVX (slower)".into() } else { on.join(", ") }
}

/// How many threads whisper gets on the CPU. They wait for each other by
/// spinning, so one more than there's room for slows them all many times
/// over: one processor is left for everything else, the popup included. More
/// than 8 barely help.
pub fn threads() -> i32 {
    threads_of(std::thread::available_parallelism().map_or(2, |n| n.get()))
}

fn threads_of(cpus: usize) -> i32 {
    cpus.saturating_sub(1).clamp(1, 8) as i32
}

/// How many threads the voice gets: more than 4 barely help, and more than
/// there are processors slow it several times over while whisper is busy too.
pub fn speech_threads() -> usize {
    std::thread::available_parallelism().map_or(2, |n| n.get()).min(4)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_processor_is_left_free() {
        assert_eq!([1, 2, 4, 8, 9, 32].map(super::threads_of), [1, 1, 3, 7, 8, 8]);
    }
}
