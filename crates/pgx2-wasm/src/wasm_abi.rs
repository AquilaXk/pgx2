#![cfg_attr(not(target_arch = "wasm32"), forbid(unsafe_code))]

//! Zero-`unsafe` `wasm32-unknown-unknown` C-ABI linear-memory exports for `pgx2-wasm`.
//!
//! Host-allocated transfer buffers are tracked safely in a `Mutex<BTreeMap<usize, Vec<u8>>>`
//! table keyed by each buffer's linear-memory address, avoiding raw pointer dereferences
//! completely while preserving the standard `pgx2_alloc` / `pgx2_dealloc` JS contract.

use crate::session::{
    inspect_bytes_json, verify_pages_bytes, WasmSessionStore, MAX_WASM_DOCUMENT_BYTES,
};
use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

static STORE: OnceLock<Mutex<WasmSessionStore>> = OnceLock::new();
static ALLOCS: OnceLock<Mutex<BTreeMap<usize, Vec<u8>>>> = OnceLock::new();
static GLOBAL_OUT: OnceLock<Mutex<Vec<u8>>> = OnceLock::new();

fn with_global_out<R>(f: impl FnOnce(&mut Vec<u8>) -> R) -> R {
    let m = GLOBAL_OUT.get_or_init(|| Mutex::new(Vec::new()));
    let mut guard = match m.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    f(&mut guard)
}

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

fn zeroize_bytes(buf: &mut [u8]) {
    buf.fill(0);
    core::hint::black_box(buf);
}

/// Injects a 32-byte host entropy seed for deterministic encryption on `wasm32`.
#[no_mangle]
pub extern "C" fn pgx2_set_entropy_seed(ptr: *const u8, len: usize) -> i32 {
    let Some(mut raw) = read_staged_bytes(ptr, len) else {
        return -1;
    };
    if raw.len() != 32 {
        zeroize_bytes(&mut raw);
        return -1;
    }
    let mut seed = [0u8; 32];
    seed.copy_from_slice(&raw);
    zeroize_bytes(&mut raw);
    pgx2_crypto::set_host_entropy_seed(seed);
    zeroize_bytes(&mut seed);
    0
}

/// Sets the monotonic host clock timestamp in nanoseconds for query profiling on `wasm32`.
#[no_mangle]
pub extern "C" fn pgx2_set_clock_ns(ns: u64) {
    pgx2_query::set_host_clock_ns(ns);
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

/// Renders a page at an exact floating-point DPI into the session's RGBA8 framebuffer.
#[no_mangle]
pub extern "C" fn pgx2_render_page_rgba_exact_dpi(handle: u32, page_idx: u32, dpi: f32) -> i32 {
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.render_page_scene_rgba_exact_dpi(page_idx as usize, dpi) {
            Ok(_) => 0,
            Err(_) => -2,
        },
        None => -1,
    })
}

/// Export alias matching `render_page_scene_rgba_exact_dpi` for exact floating-point DPI rendering.
#[no_mangle]
pub extern "C" fn render_page_scene_rgba_exact_dpi(handle: u32, page_idx: u32, dpi: f32) -> i32 {
    pgx2_render_page_rgba_exact_dpi(handle, page_idx, dpi)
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

/// Returns the linear-memory pointer to the global output buffer (used by sessionless calls).
#[no_mangle]
pub extern "C" fn pgx2_global_out_ptr() -> *const u8 {
    with_global_out(|buf| {
        if buf.is_empty() {
            core::ptr::null()
        } else {
            buf.as_ptr()
        }
    })
}

/// Returns the byte length of the global output buffer.
#[no_mangle]
pub extern "C" fn pgx2_global_out_len() -> usize {
    with_global_out(|buf| buf.len())
}

/// Inspects raw archive bytes (detecting `.iwpv2` encryption and password hint) into `global_out`.
#[no_mangle]
pub extern "C" fn pgx2_inspect_bytes_json(ptr: *const u8, len: usize) -> i32 {
    let bytes = read_staged_bytes(ptr, len).unwrap_or_default();
    let json = inspect_bytes_json(&bytes);
    with_global_out(|buf| {
        *buf = json.into_bytes();
        buf.len() as i32
    })
}

/// Writes per-page pt dimensions, margins, and facing-spread slots JSON into `last_out`.
#[no_mangle]
pub extern "C" fn pgx2_get_pages_layout_json(handle: u32) -> i32 {
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.get_pages_layout_json() {
            Ok(len) => len as i32,
            Err(_) => -2,
        },
        None => -1,
    })
}

/// Hit-tests a page point `(x_pt, y_pt)` and writes resolved target JSON into `last_out`.
#[no_mangle]
pub extern "C" fn pgx2_hit_test_json(handle: u32, page_idx: u32, x_pt: f32, y_pt: f32) -> i32 {
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.hit_test_json(page_idx as usize, x_pt, y_pt) {
            Ok(len) => len as i32,
            Err(_) => -2,
        },
        None => -1,
    })
}

/// Computes multi-line selection highlight rectangles JSON at exact `dpi` into `last_out`.
#[no_mangle]
pub extern "C" fn pgx2_get_selection_rects_json(
    handle: u32,
    start_u16: u32,
    end_u16: u32,
    dpi: u32,
) -> i32 {
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.get_selection_rects_json(start_u16, end_u16, dpi) {
            Ok(len) => len as i32,
            Err(_) => -2,
        },
        None => -1,
    })
}

/// Reads the UTF-16 range `[start, end)` from body text into `last_out` as UTF-8 bytes.
#[no_mangle]
pub extern "C" fn pgx2_read_utf16_range(handle: u32, start: u32, end: u32) -> i32 {
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.read_utf16_range(start, end) {
            Ok(len) => len as i32,
            Err(_) => -2,
        },
        None => -1,
    })
}

/// Types coalesced UTF-8 text at `offset` in UTF-16 units.
#[no_mangle]
pub extern "C" fn pgx2_type_coalesced_utf16(
    handle: u32,
    offset: u32,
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
        Some(sess) => match sess.type_coalesced_utf16(offset, text) {
            Ok(()) => 0,
            Err(_) => -3,
        },
        None => -1,
    })
}

/// Updates (`active != 0`) or commits (`active == 0`) an IME composition span.
#[no_mangle]
pub extern "C" fn pgx2_set_ime_composition(
    handle: u32,
    active: u32,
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
        Some(sess) => match sess.set_ime_composition(active != 0, start, end, text) {
            Ok(caret) => caret as i32,
            Err(_) => -3,
        },
        None => -1,
    })
}

/// Searches body text for `query` and writes matches JSON into `last_out`.
#[no_mangle]
pub extern "C" fn pgx2_find_text_json(
    handle: u32,
    query_ptr: *const u8,
    query_len: usize,
    case_sensitive: u32,
) -> i32 {
    let Some(raw) = read_staged_bytes(query_ptr, query_len) else {
        return -2;
    };
    let Ok(query) = core::str::from_utf8(&raw) else {
        return -2;
    };
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.find_text_json(query, case_sensitive != 0) {
            Ok(len) => len as i32,
            Err(_) => -3,
        },
        None => -1,
    })
}

/// Decrypts and opens a password-protected `.iwpv2` `.pages` archive.
#[no_mangle]
pub extern "C" fn pgx2_open_bytes_with_password(
    handle: u32,
    ptr: *const u8,
    len: usize,
    pw_ptr: *const u8,
    pw_len: usize,
) -> i32 {
    let Some(bytes) = read_staged_bytes(ptr, len) else {
        return -2;
    };
    let Some(mut pw_raw) = read_staged_bytes(pw_ptr, pw_len) else {
        return -2;
    };
    let rc = match core::str::from_utf8(&pw_raw) {
        Ok(pw) => with_store(|s| match s.get_mut(handle) {
            Some(sess) => match sess.open_bytes_with_password(&bytes, pw) {
                Ok(pc) => pc as i32,
                Err(_) => -3,
            },
            None => -1,
        }),
        Err(_) => -2,
    };
    zeroize_bytes(&mut pw_raw);
    rc
}

/// Opens a `.template` archive with a fresh document identifier.
#[no_mangle]
pub extern "C" fn pgx2_open_template_bytes(handle: u32, ptr: *const u8, len: usize) -> i32 {
    let Some(bytes) = read_staged_bytes(ptr, len) else {
        return -2;
    };
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.open_template_bytes(&bytes) {
            Ok(pc) => pc as i32,
            Err(_) => -2,
        },
        None => -1,
    })
}

/// Saves the open document as an encrypted `.iwpv2` `.pages` archive into `last_out`.
#[no_mangle]
pub extern "C" fn pgx2_save_encrypted_pages(
    handle: u32,
    pw_ptr: *const u8,
    pw_len: usize,
    hint_ptr: *const u8,
    hint_len: usize,
) -> i32 {
    let Some(mut pw_raw) = read_staged_bytes(pw_ptr, pw_len) else {
        return -2;
    };
    let hint_owned = read_staged_bytes(hint_ptr, hint_len)
        .and_then(|b| String::from_utf8(b).ok())
        .filter(|s| !s.is_empty());
    let rc = match core::str::from_utf8(&pw_raw) {
        Ok(pw) => with_store(|s| match s.get_mut(handle) {
            Some(sess) => match sess.save_encrypted_pages(pw, hint_owned.as_deref()) {
                Ok(len) => len as i32,
                Err(_) => -3,
            },
            None => -1,
        }),
        Err(_) => -2,
    };
    zeroize_bytes(&mut pw_raw);
    rc
}

/// Exports the open document as EPUB 3 bytes into `last_out`.
#[no_mangle]
pub extern "C" fn pgx2_export_epub(handle: u32) -> i32 {
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.export_epub() {
            Ok(len) => len as i32,
            Err(_) => -2,
        },
        None => -1,
    })
}

/// Exports the open document as UTF-8 Markdown into `last_out`.
#[no_mangle]
pub extern "C" fn pgx2_export_markdown(handle: u32) -> i32 {
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.export_markdown() {
            Ok(len) => len as i32,
            Err(_) => -2,
        },
        None => -1,
    })
}

/// Exports a single page as PNG bytes at exact `dpi` into `last_out`.
#[no_mangle]
pub extern "C" fn pgx2_export_png(handle: u32, page_idx: u32, dpi: u32) -> i32 {
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.export_png(page_idx as usize, dpi) {
            Ok(len) => len as i32,
            Err(_) => -2,
        },
        None => -1,
    })
}

/// Imports an OOXML `.docx` document into the session.
#[no_mangle]
pub extern "C" fn pgx2_import_docx(handle: u32, ptr: *const u8, len: usize) -> i32 {
    let Some(bytes) = read_staged_bytes(ptr, len) else {
        return -2;
    };
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.import_docx(&bytes) {
            Ok(pc) => pc as i32,
            Err(_) => -3,
        },
        None => -1,
    })
}

/// Imports an HTML5 document into the session.
#[no_mangle]
pub extern "C" fn pgx2_import_html(handle: u32, ptr: *const u8, len: usize) -> i32 {
    let Some(raw) = read_staged_bytes(ptr, len) else {
        return -2;
    };
    let Ok(html) = core::str::from_utf8(&raw) else {
        return -2;
    };
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.import_html(html) {
            Ok(pc) => pc as i32,
            Err(_) => -3,
        },
        None => -1,
    })
}

/// Imports an EPUB 3 document into the session.
#[no_mangle]
pub extern "C" fn pgx2_import_epub(handle: u32, ptr: *const u8, len: usize) -> i32 {
    let Some(bytes) = read_staged_bytes(ptr, len) else {
        return -2;
    };
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.import_epub(&bytes) {
            Ok(pc) => pc as i32,
            Err(_) => -3,
        },
        None => -1,
    })
}

/// Writes comprehensive document metadata JSON into `last_out`.
#[no_mangle]
pub extern "C" fn pgx2_get_document_metadata_json(handle: u32) -> i32 {
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.get_document_metadata_json() {
            Ok(len) => len as i32,
            Err(_) => -2,
        },
        None => -1,
    })
}

/// Writes active selection character/paragraph style JSON into `last_out`.
#[no_mangle]
pub extern "C" fn pgx2_get_selection_style_json(handle: u32, start_u16: u32, end_u16: u32) -> i32 {
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.get_selection_style_json(start_u16, end_u16) {
            Ok(len) => len as i32,
            Err(_) => -2,
        },
        None => -1,
    })
}

/// Applies JSON-encoded character formatting over `[startUtf16, endUtf16)`.
#[no_mangle]
pub extern "C" fn pgx2_apply_character_style_json(handle: u32, ptr: *const u8, len: usize) -> i32 {
    let Some(raw) = read_staged_bytes(ptr, len) else {
        return -2;
    };
    let Ok(json) = core::str::from_utf8(&raw) else {
        return -2;
    };
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.apply_character_style_json(json) {
            Ok(()) => 0,
            Err(_) => -3,
        },
        None => -1,
    })
}

/// Applies JSON-encoded paragraph formatting (alignment, spacing, indents, columns).
#[no_mangle]
pub extern "C" fn pgx2_set_paragraph_style_json(handle: u32, ptr: *const u8, len: usize) -> i32 {
    let Some(raw) = read_staged_bytes(ptr, len) else {
        return -2;
    };
    let Ok(json) = core::str::from_utf8(&raw) else {
        return -2;
    };
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.set_paragraph_style_json(json) {
            Ok(()) => 0,
            Err(_) => -3,
        },
        None => -1,
    })
}

/// Updates JSON-encoded page setup (paper size, margins, headers/footers, facing pages, mode).
#[no_mangle]
pub extern "C" fn pgx2_set_page_setup_json(handle: u32, ptr: *const u8, len: usize) -> i32 {
    let Some(raw) = read_staged_bytes(ptr, len) else {
        return -2;
    };
    let Ok(json) = core::str::from_utf8(&raw) else {
        return -2;
    };
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.set_page_setup_json(json) {
            Ok(()) => 0,
            Err(_) => -3,
        },
        None => -1,
    })
}

/// Mutates a table cell from JSON payload `{ tableIndex, row, col, text|number|bool, ... }`.
#[no_mangle]
pub extern "C" fn pgx2_mutate_table_cell_json(handle: u32, ptr: *const u8, len: usize) -> i32 {
    let Some(raw) = read_staged_bytes(ptr, len) else {
        return -2;
    };
    let Ok(json) = core::str::from_utf8(&raw) else {
        return -2;
    };
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.mutate_table_cell_json(json) {
            Ok(()) => 0,
            Err(_) => -3,
        },
        None => -1,
    })
}

/// Inserts a footnote at `offset` with UTF-8 note text.
#[no_mangle]
pub extern "C" fn pgx2_insert_footnote(
    handle: u32,
    offset: u32,
    ptr: *const u8,
    len: usize,
) -> i32 {
    let Some(raw) = read_staged_bytes(ptr, len) else {
        return -2;
    };
    let Ok(text) = core::str::from_utf8(&raw) else {
        return -2;
    };
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.insert_footnote(offset, text) {
            Ok(oid) => oid as i32,
            Err(_) => -3,
        },
        None => -1,
    })
}

/// Deletes a footnote anchor at UTF-16 `offset`.
#[no_mangle]
pub extern "C" fn pgx2_delete_footnote(handle: u32, offset: u32) -> i32 {
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.delete_footnote(offset) {
            Ok(()) => 0,
            Err(_) => -3,
        },
        None => -1,
    })
}

/// Inserts a hyperlink over `[start, end)` pointing to UTF-8 `url`.
#[no_mangle]
pub extern "C" fn pgx2_insert_hyperlink(
    handle: u32,
    start: u32,
    end: u32,
    ptr: *const u8,
    len: usize,
) -> i32 {
    let Some(raw) = read_staged_bytes(ptr, len) else {
        return -2;
    };
    let Ok(url) = core::str::from_utf8(&raw) else {
        return -2;
    };
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.insert_hyperlink(start, end, url) {
            Ok(oid) => oid as i32,
            Err(_) => -3,
        },
        None => -1,
    })
}

/// Inserts a Table of Contents with UTF-8 `title` and `scope` (`0`=document, `1`=section, `2`=to next TOC).
#[no_mangle]
pub extern "C" fn pgx2_insert_toc(handle: u32, ptr: *const u8, len: usize, scope: u32) -> i32 {
    let Some(raw) = read_staged_bytes(ptr, len) else {
        return -2;
    };
    let Ok(title) = core::str::from_utf8(&raw) else {
        return -2;
    };
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.insert_toc(title, scope) {
            Ok(oid) => oid as i32,
            Err(_) => -3,
        },
        None => -1,
    })
}

/// Resolves all tracked changes (`accept != 0` accepts all, `0` rejects all).
#[no_mangle]
pub extern "C" fn pgx2_resolve_tracked_changes(handle: u32, accept: u32) -> i32 {
    with_store(|s| match s.get_mut(handle) {
        Some(sess) => match sess.resolve_tracked_changes(accept != 0) {
            Ok(cnt) => cnt as i32,
            Err(_) => -3,
        },
        None => -1,
    })
}
