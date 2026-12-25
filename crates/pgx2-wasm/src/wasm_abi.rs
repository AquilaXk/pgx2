//! `wasm32-unknown-unknown` C-ABI linear-memory exports for `@consorsoffice/pgx2-wasm`.
//!
//! Strictly compiled only for `target_arch = "wasm32"`. Every core engine crate remains
//! `#![forbid(unsafe_code)]`; pointer decoding is confined to this thin FFI boundary.

use crate::session::{verify_pages_bytes, WasmSessionStore};
use std::alloc::{alloc, dealloc, Layout};
use std::sync::{Mutex, OnceLock};

static STORE: OnceLock<Mutex<WasmSessionStore>> = OnceLock::new();

fn with_store<R>(f: impl FnOnce(&mut WasmSessionStore) -> R) -> R {
    let m = STORE.get_or_init(|| Mutex::new(WasmSessionStore::new()));
    let mut guard = match m.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    f(&mut guard)
}

unsafe fn slice_from_raw<'a>(ptr: *const u8, len: usize) -> &'a [u8] {
    if ptr.is_null() || len == 0 {
        &[]
    } else {
        core::slice::from_raw_parts(ptr, len)
    }
}

#[no_mangle]
pub extern "C" fn pgx2_alloc(len: usize) -> *mut u8 {
    if len == 0 {
        return core::ptr::null_mut();
    }
    let Ok(layout) = Layout::from_size_align(len, 1) else {
        return core::ptr::null_mut();
    };
    unsafe { alloc(layout) }
}

#[no_mangle]
pub extern "C" fn pgx2_dealloc(ptr: *mut u8, len: usize) {
    if ptr.is_null() || len == 0 {
        return;
    }
    if let Ok(layout) = Layout::from_size_align(len, 1) {
        unsafe { dealloc(ptr, layout) };
    }
}

#[no_mangle]
pub extern "C" fn pgx2_set_entropy_seed(ptr: *const u8, len: usize) -> i32 {
    let raw = unsafe { slice_from_raw(ptr, len) };
    if raw.len() != 32 {
        return -1;
    }
    let mut seed = [0u8; 32];
    seed.copy_from_slice(raw);
    pgx2_crypto::set_host_entropy_seed(seed);
    0
}

#[no_mangle]
pub extern "C" fn pgx2_set_clock_ns(ns: u64) {
    pgx2_query::set_host_clock_ns(ns);
}

#[no_mangle]
pub extern "C" fn pgx2_session_new() -> u32 {
    with_store(|s| s.create())
}

#[no_mangle]
pub extern "C" fn pgx2_session_free(handle: u32) -> i32 {
    with_store(|s| if s.remove(handle) { 0 } else { -1 })
}

#[no_mangle]
pub extern "C" fn pgx2_register_font_bytes(
    handle: u32,
    name_ptr: *const u8,
    name_len: usize,
    data_ptr: *const u8,
    data_len: usize,
    face_index: u32,
) -> i32 {
    let name_bytes = unsafe { slice_from_raw(name_ptr, name_len) };
    let data = unsafe { slice_from_raw(data_ptr, data_len) };
    let Ok(family) = core::str::from_utf8(name_bytes) else {
        return -2;
    };
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.register_font_bytes(family, data.to_vec(), face_index as usize) {
            Ok(()) => 0,
            Err(_) => -3,
        },
        None => -1,
    })
}

#[no_mangle]
pub extern "C" fn pgx2_open_bytes(handle: u32, ptr: *const u8, len: usize) -> i32 {
    let bytes = unsafe { slice_from_raw(ptr, len) };
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.open_bytes(bytes) {
            Ok(pc) => pc as i32,
            Err(_) => -2,
        },
        None => -1,
    })
}

#[no_mangle]
pub extern "C" fn pgx2_create_blank(handle: u32) -> i32 {
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.create_blank() {
            Ok(pc) => pc as i32,
            Err(_) => -2,
        },
        None => -1,
    })
}

#[no_mangle]
pub extern "C" fn pgx2_page_count(handle: u32) -> i32 {
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.page_count() {
            Ok(pc) => pc as i32,
            Err(_) => -2,
        },
        None => -1,
    })
}

#[no_mangle]
pub extern "C" fn pgx2_render_page_rgba(handle: u32, page_idx: u32, dpi: u32) -> i32 {
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.render_page_rgba(page_idx as usize, dpi) {
            Ok(_) => 0,
            Err(_) => -2,
        },
        None => -1,
    })
}

#[no_mangle]
pub extern "C" fn pgx2_last_rgba_ptr(handle: u32) -> *const u8 {
    with_store(|s| match s.get(handle) {
        Some(sess) if !sess.last_rgba_bytes().is_empty() => sess.last_rgba_bytes().as_ptr(),
        _ => core::ptr::null(),
    })
}

#[no_mangle]
pub extern "C" fn pgx2_last_rgba_len(handle: u32) -> usize {
    with_store(|s| {
        s.get(handle)
            .map(|sess| sess.last_rgba_bytes().len())
            .unwrap_or(0)
    })
}

#[no_mangle]
pub extern "C" fn pgx2_last_rgba_width(handle: u32) -> u32 {
    with_store(|s| {
        s.get(handle)
            .map(|sess| sess.last_rgba_dims().0)
            .unwrap_or(0)
    })
}

#[no_mangle]
pub extern "C" fn pgx2_last_rgba_height(handle: u32) -> u32 {
    with_store(|s| {
        s.get(handle)
            .map(|sess| sess.last_rgba_dims().1)
            .unwrap_or(0)
    })
}

#[no_mangle]
pub extern "C" fn pgx2_render_pgxw(handle: u32, page_idx: u32, dpi: u32) -> i32 {
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.render_pgxw(page_idx as usize, dpi) {
            Ok(len) => len as i32,
            Err(_) => -2,
        },
        None => -1,
    })
}

#[no_mangle]
pub extern "C" fn pgx2_last_out_ptr(handle: u32) -> *const u8 {
    with_store(|s| match s.get(handle) {
        Some(sess) if !sess.last_out_bytes().is_empty() => sess.last_out_bytes().as_ptr(),
        _ => core::ptr::null(),
    })
}

#[no_mangle]
pub extern "C" fn pgx2_last_out_len(handle: u32) -> usize {
    with_store(|s| {
        s.get(handle)
            .map(|sess| sess.last_out_bytes().len())
            .unwrap_or(0)
    })
}

#[no_mangle]
pub extern "C" fn pgx2_edit_replace_utf16(
    handle: u32,
    start: u32,
    end: u32,
    text_ptr: *const u8,
    text_len: usize,
) -> i32 {
    let raw = unsafe { slice_from_raw(text_ptr, text_len) };
    let Ok(text) = core::str::from_utf8(raw) else {
        return -2;
    };
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.edit_replace_utf16(start, end, text) {
            Ok(()) => 0,
            Err(_) => -3,
        },
        None => -1,
    })
}

#[no_mangle]
pub extern "C" fn pgx2_undo(handle: u32) -> i32 {
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.undo() {
            Ok(()) => 0,
            Err(_) => -2,
        },
        None => -1,
    })
}

#[no_mangle]
pub extern "C" fn pgx2_redo(handle: u32) -> i32 {
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.redo() {
            Ok(()) => 0,
            Err(_) => -2,
        },
        None => -1,
    })
}

#[no_mangle]
pub extern "C" fn pgx2_export_pdf(handle: u32) -> i32 {
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.export_pdf() {
            Ok(len) => len as i32,
            Err(_) => -2,
        },
        None => -1,
    })
}

#[no_mangle]
pub extern "C" fn pgx2_save_pages(handle: u32) -> i32 {
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.save_pages() {
            Ok(len) => len as i32,
            Err(_) => -2,
        },
        None => -1,
    })
}

#[no_mangle]
pub extern "C" fn pgx2_export_docx(handle: u32) -> i32 {
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.export_docx() {
            Ok(len) => len as i32,
            Err(_) => -2,
        },
        None => -1,
    })
}

#[no_mangle]
pub extern "C" fn pgx2_export_html(handle: u32) -> i32 {
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.export_html() {
            Ok(len) => len as i32,
            Err(_) => -2,
        },
        None => -1,
    })
}

#[no_mangle]
pub extern "C" fn pgx2_verify_bytes(ptr: *const u8, len: usize) -> i32 {
    let bytes = unsafe { slice_from_raw(ptr, len) };
    if verify_pages_bytes(bytes) {
        1
    } else {
        0
    }
}

#[no_mangle]
pub extern "C" fn pgx2_get_state_json(handle: u32) -> i32 {
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.get_state_json() {
            Ok(len) => len as i32,
            Err(_) => -2,
        },
        None => -1,
    })
}

#[no_mangle]
pub extern "C" fn pgx2_last_error(handle: u32) -> i32 {
    with_store(|s| {
        s.get(handle)
            .map(|sess| sess.last_error_bytes().len() as i32)
            .unwrap_or(0)
    })
}

#[no_mangle]
pub extern "C" fn pgx2_last_error_ptr(handle: u32) -> *const u8 {
    with_store(|s| match s.get(handle) {
        Some(sess) if !sess.last_error_bytes().is_empty() => sess.last_error_bytes().as_ptr(),
        _ => core::ptr::null(),
    })
}
