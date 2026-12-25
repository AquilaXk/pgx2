#![cfg_attr(not(target_arch = "wasm32"), forbid(unsafe_code))]

//! Zero-`unsafe` `wasm32-unknown-unknown` C-ABI linear-memory exports for `pgx2-wasm`.
//!
//! Host-allocated transfer buffers are tracked safely in a `Mutex<BTreeMap<usize, Vec<u8>>>`
//! table keyed by each buffer's linear-memory address, avoiding raw pointer dereferences
//! completely while preserving the standard `pgx2_alloc` / `pgx2_dealloc` JS contract.

use crate::session::{verify_pages_bytes, WasmSessionStore, MAX_WASM_DOCUMENT_BYTES};
use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

static STORE: OnceLock<Mutex<WasmSessionStore>> = OnceLock::new();
static ALLOCS: OnceLock<Mutex<BTreeMap<usize, Vec<u8>>>> = OnceLock::new();

fn with_store<R>(f: impl FnOnce(&mut WasmSessionStore) -> R) -> R {
    let m = STORE.get_or_init(|| Mutex::new(WasmSessionStore::new()));
    let mut guard = match m.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    f(&mut guard)
}

fn with_allocs<R>(f: impl FnOnce(&mut BTreeMap<usize, Vec<u8>>) -> R) -> R {
    let m = ALLOCS.get_or_init(|| Mutex::new(BTreeMap::new()));
    let mut guard = match m.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    f(&mut guard)
}

fn read_staged_bytes(ptr: *const u8, len: usize) -> Option<Vec<u8>> {
    if len == 0 {
        return Some(Vec::new());
    }
    if ptr.is_null() {
        return None;
    }
    let addr = ptr as usize;
    with_allocs(|map| {
        map.get(&addr)
            .filter(|buf| buf.len() >= len)
            .map(|buf| buf[..len].to_vec())
    })
}

/// Allocates a safe zero-initialized host staging buffer in linear memory.
#[no_mangle]
pub extern "C" fn pgx2_alloc(len: usize) -> *mut u8 {
    if len == 0 || len > MAX_WASM_DOCUMENT_BYTES {
        return core::ptr::null_mut();
    }
    let mut buf = vec![0u8; len];
    let ptr = buf.as_mut_ptr();
    let addr = ptr as usize;
    with_allocs(|map| {
        map.insert(addr, buf);
    });
    ptr
}

/// Releases a host staging buffer previously allocated via `pgx2_alloc`.
#[no_mangle]
pub extern "C" fn pgx2_dealloc(ptr: *mut u8, _len: usize) {
    if ptr.is_null() {
        return;
    }
    let addr = ptr as usize;
    with_allocs(|map| {
        map.remove(&addr);
    });
}

/// Injects a 32-byte host entropy seed for deterministic encryption on `wasm32`.
#[no_mangle]
pub extern "C" fn pgx2_set_entropy_seed(ptr: *const u8, len: usize) -> i32 {
    let Some(raw) = read_staged_bytes(ptr, len) else {
        return -1;
    };
    if raw.len() != 32 {
        return -1;
    }
    let mut seed = [0u8; 32];
    seed.copy_from_slice(&raw);
    pgx2::pgx2_crypto::set_host_entropy_seed(seed);
    0
}

/// Sets the monotonic host clock timestamp in nanoseconds for query profiling on `wasm32`.
#[no_mangle]
pub extern "C" fn pgx2_set_clock_ns(ns: u64) {
    pgx2::pgx2_query::set_host_clock_ns(ns);
}

/// Creates a new isolated document session handle.
#[no_mangle]
pub extern "C" fn pgx2_session_new() -> u32 {
    with_store(|s| s.create())
}

/// Frees an existing document session handle.
#[no_mangle]
pub extern "C" fn pgx2_session_free(handle: u32) -> i32 {
    with_store(|s| if s.remove(handle) { 0 } else { -1 })
}

/// Registers host font bytes (`TTF`/`OTF`/`TTC`) under a family alias for a session.
#[no_mangle]
pub extern "C" fn pgx2_register_font_bytes(
    handle: u32,
    name_ptr: *const u8,
    name_len: usize,
    data_ptr: *const u8,
    data_len: usize,
    face_index: u32,
) -> i32 {
    let Some(name_bytes) = read_staged_bytes(name_ptr, name_len) else {
        return -2;
    };
    let Some(data) = read_staged_bytes(data_ptr, data_len) else {
        return -2;
    };
    let Ok(family) = core::str::from_utf8(&name_bytes) else {
        return -2;
    };
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.register_font_bytes(family, data, face_index as usize) {
            Ok(()) => 0,
            Err(_) => -3,
        },
        None => -1,
    })
}

/// Opens a `.pages` archive from a host-staged linear-memory buffer.
#[no_mangle]
pub extern "C" fn pgx2_open_bytes(handle: u32, ptr: *const u8, len: usize) -> i32 {
    let Some(bytes) = read_staged_bytes(ptr, len) else {
        return -2;
    };
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.open_bytes(&bytes) {
            Ok(pc) => pc as i32,
            Err(_) => -2,
        },
        None => -1,
    })
}

/// Creates a blank A4 document in the given session.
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

/// Creates a rich multi-feature synthetic sample `.pages` document in the given session.
#[no_mangle]
pub extern "C" fn pgx2_create_sample(handle: u32) -> i32 {
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.create_sample() {
            Ok(pc) => pc as i32,
            Err(_) => -2,
        },
        None => -1,
    })
}

/// Returns the laid-out page count of the open document.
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

/// Renders a page to RGBA8 pixels held inside the session framebuffer.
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

/// Returns the linear-memory pointer to the session's last RGBA8 pixel buffer.
#[no_mangle]
pub extern "C" fn pgx2_last_rgba_ptr(handle: u32) -> *const u8 {
    with_store(|s| match s.get(handle) {
        Some(sess) if !sess.last_rgba_bytes().is_empty() => sess.last_rgba_bytes().as_ptr(),
        _ => core::ptr::null(),
    })
}

/// Returns the byte length of the session's last RGBA8 pixel buffer.
#[no_mangle]
pub extern "C" fn pgx2_last_rgba_len(handle: u32) -> usize {
    with_store(|s| {
        s.get(handle)
            .map(|sess| sess.last_rgba_bytes().len())
            .unwrap_or(0)
    })
}

/// Returns the pixel width of the session's last RGBA8 frame.
#[no_mangle]
pub extern "C" fn pgx2_last_rgba_width(handle: u32) -> u32 {
    with_store(|s| {
        s.get(handle)
            .map(|sess| sess.last_rgba_dims().0)
            .unwrap_or(0)
    })
}

/// Returns the pixel height of the session's last RGBA8 frame.
#[no_mangle]
pub extern "C" fn pgx2_last_rgba_height(handle: u32) -> u32 {
    with_store(|s| {
        s.get(handle)
            .map(|sess| sess.last_rgba_dims().1)
            .unwrap_or(0)
    })
}

/// Compiles a page to a `PGXW` binary Canvas2D command buffer.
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

/// Returns the linear-memory pointer to the session's last output buffer.
#[no_mangle]
pub extern "C" fn pgx2_last_out_ptr(handle: u32) -> *const u8 {
    with_store(|s| match s.get(handle) {
        Some(sess) if !sess.last_out_bytes().is_empty() => sess.last_out_bytes().as_ptr(),
        _ => core::ptr::null(),
    })
}

/// Returns the byte length of the session's last output buffer.
#[no_mangle]
pub extern "C" fn pgx2_last_out_len(handle: u32) -> usize {
    with_store(|s| {
        s.get(handle)
            .map(|sess| sess.last_out_bytes().len())
            .unwrap_or(0)
    })
}

/// Replaces a UTF-16 character range with UTF-8 text from linear memory.
#[no_mangle]
pub extern "C" fn pgx2_edit_replace_utf16(
    handle: u32,
    start: u32,
    end: u32,
    text_ptr: *const u8,
    text_len: usize,
) -> i32 {
    let Some(raw) = read_staged_bytes(text_ptr, text_len) else {
        return -2;
    };
    let Ok(text) = core::str::from_utf8(&raw) else {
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

/// Sets the active UTF-16 caret offset in the given session.
#[no_mangle]
pub extern "C" fn pgx2_set_caret_utf16(handle: u32, offset: u32) -> i32 {
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => {
            sess.set_caret_utf16(offset);
            0
        }
        None => -1,
    })
}

/// Computes the real layout caret rectangle JSON into `last_out`. Pass `offset < 0` for the current caret.
#[no_mangle]
pub extern "C" fn pgx2_get_caret_rect_json(handle: u32, offset: i32, dpi: u32) -> i32 {
    let opt_off = if offset < 0 {
        None
    } else {
        Some(offset as u32)
    };
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.get_caret_rect_json(opt_off, dpi) {
            Ok(len) => len as i32,
            Err(_) => -2,
        },
        None => -1,
    })
}

/// Reads a range of body paragraphs into `last_out` as JSON for host office shell Copilot RPCs.
#[no_mangle]
pub extern "C" fn pgx2_read_paragraph_range_json(handle: u32, start: u32, count: u32) -> i32 {
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.read_paragraph_range_json(start, count) {
            Ok(len) => len as i32,
            Err(_) => -2,
        },
        None => -1,
    })
}

/// Applies JSON-encoded Copilot edits to the open document and writes the summary JSON to `last_out`.
#[no_mangle]
pub extern "C" fn pgx2_apply_copilot_edits(handle: u32, ptr: *const u8, len: usize) -> i32 {
    let Some(raw) = read_staged_bytes(ptr, len) else {
        return -2;
    };
    let Ok(json_str) = core::str::from_utf8(&raw) else {
        return -2;
    };
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.apply_copilot_edits(json_str) {
            Ok(out_len) => out_len as i32,
            Err(_) => -3,
        },
        None => -1,
    })
}

/// Undoes the most recent edit in the session.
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

/// Redoes the most recently undone edit in the session.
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

/// Exports the open document as PDF 1.7 bytes into `last_out`.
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

/// Saves the open document as `.pages` archive bytes into `last_out`.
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

/// Exports the open document as OOXML `.docx` bytes into `last_out`.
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

/// Exports the open document as HTML5 UTF-8 bytes into `last_out`.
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

/// Validates whether a staged buffer contains a readable `.pages` document (`1` = valid, `0` = invalid).
#[no_mangle]
pub extern "C" fn pgx2_verify_bytes(ptr: *const u8, len: usize) -> i32 {
    let Some(bytes) = read_staged_bytes(ptr, len) else {
        return 0;
    };
    if verify_pages_bytes(&bytes) {
        1
    } else {
        0
    }
}

/// Writes the current session document state JSON into `last_out`.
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

/// Returns the byte length of the session's last UTF-8 error message.
#[no_mangle]
pub extern "C" fn pgx2_last_error(handle: u32) -> i32 {
    with_store(|s| {
        s.get(handle)
            .map(|sess| sess.last_error_bytes().len() as i32)
            .unwrap_or(0)
    })
}

/// Returns the linear-memory pointer to the session's last UTF-8 error message.
#[no_mangle]
pub extern "C" fn pgx2_last_error_ptr(handle: u32) -> *const u8 {
    with_store(|s| match s.get(handle) {
        Some(sess) if !sess.last_error_bytes().is_empty() => sess.last_error_bytes().as_ptr(),
        _ => core::ptr::null(),
    })
}
