#![forbid(unsafe_code)]

use crate::header::{sniff_image_format, ImageError, ImageFormat};

const B64_ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

const fn build_b64_decode_lut() -> [u8; 256] {
    let mut lut = [0xFFu8; 256];
    let mut i = 0usize;
    while i < 64 {
        lut[B64_ALPHABET[i] as usize] = i as u8;
        i += 1;
    }
    lut[b'-' as usize] = 62;
    lut[b'_' as usize] = 63;
    lut
}

const B64_DECODE_LUT: [u8; 256] = build_b64_decode_lut();

/// Computes or performs `encode_base64` in `base64_uri`.
pub fn encode_base64(bytes: &[u8]) -> String {
    let out_len = bytes.len().div_ceil(3) * 4;
    let mut out = Vec::with_capacity(out_len);
    let (chunks, rem) = bytes.as_chunks::<3>();
    for c in chunks {
        let n = ((c[0] as u32) << 16) | ((c[1] as u32) << 8) | (c[2] as u32);
        out.push(B64_ALPHABET[((n >> 18) & 63) as usize]);
        out.push(B64_ALPHABET[((n >> 12) & 63) as usize]);
        out.push(B64_ALPHABET[((n >> 6) & 63) as usize]);
        out.push(B64_ALPHABET[(n & 63) as usize]);
    }
    match rem.len() {
        1 => {
            let n = (rem[0] as u32) << 16;
            out.push(B64_ALPHABET[((n >> 18) & 63) as usize]);
            out.push(B64_ALPHABET[((n >> 12) & 63) as usize]);
            out.push(b'=');
            out.push(b'=');
        }
        2 => {
            let n = ((rem[0] as u32) << 16) | ((rem[1] as u32) << 8);
            out.push(B64_ALPHABET[((n >> 18) & 63) as usize]);
            out.push(B64_ALPHABET[((n >> 12) & 63) as usize]);
            out.push(B64_ALPHABET[((n >> 6) & 63) as usize]);
            out.push(b'=');
        }
        _ => {}
    }
    String::from_utf8(out).unwrap_or_default()
}

/// Computes or performs `decode_base64` in `base64_uri`.
pub fn decode_base64(text: &str) -> Result<Vec<u8>, ImageError> {
    let mut out = Vec::with_capacity((text.len() * 3) / 4);
    let mut quad = [0u8; 4];
    let mut qlen = 0usize;
    let mut pad_count = 0usize;

    for &b in text.as_bytes() {
        if b == b' ' || b == b'\n' || b == b'\r' || b == b'\t' {
            continue;
        }
        if b == b'=' {
            quad[qlen] = 0;
            qlen += 1;
            pad_count += 1;
        } else {
            if pad_count > 0 {
                return Err(ImageError::CorruptHeader("Base64 data after '=' padding"));
            }
            let v = B64_DECODE_LUT[b as usize];
            if v == 0xFF {
                return Err(ImageError::CorruptHeader("Base64 invalid character"));
            }
            quad[qlen] = v;
            qlen += 1;
        }
        if qlen == 4 {
            let n = ((quad[0] as u32) << 18)
                | ((quad[1] as u32) << 12)
                | ((quad[2] as u32) << 6)
                | (quad[3] as u32);
            out.push(((n >> 16) & 0xFF) as u8);
            if pad_count < 2 {
                out.push(((n >> 8) & 0xFF) as u8);
            }
            if pad_count == 0 {
                out.push((n & 0xFF) as u8);
            }
            qlen = 0;
            pad_count = 0;
        }
    }

    if qlen != 0 {
        if qlen == 1 {
            return Err(ImageError::CorruptHeader("Base64 truncated 1-char tail"));
        }
        let n = ((quad[0] as u32) << 18) | ((quad[1] as u32) << 12) | ((quad[2] as u32) << 6);
        out.push(((n >> 16) & 0xFF) as u8);
        if qlen == 3 {
            out.push(((n >> 8) & 0xFF) as u8);
        }
    }

    Ok(out)
}

/// Computes or performs `format_data_uri` in `base64_uri`.
pub fn format_data_uri(mime: &str, payload: &[u8]) -> String {
    let b64_len = payload.len().div_ceil(3) * 4;
    let mut uri = String::with_capacity(mime.len() + 13 + b64_len);
    uri.push_str("data:");
    uri.push_str(mime);
    uri.push_str(";base64,");
    uri.push_str(&encode_base64(payload));
    uri
}

/// Computes or performs `raw_bytes_to_svg_data_uri_fast` in `base64_uri`.
pub fn raw_bytes_to_svg_data_uri_fast(
    bytes: &[u8],
    budget: &pgx2_contracts::SecurityBudget,
) -> Result<String, ImageError> {
    let fmt = sniff_image_format(bytes).ok_or(ImageError::UnrecognizedSignature)?;
    if fmt.is_svg_native_embed() {
        let hdr = crate::header::probe_image_header(bytes, budget)?;
        if hdr.orientation == crate::header::ExifOrientation::Normal {
            return Ok(format_data_uri(fmt.mime_type(), bytes));
        }
    }
    let decoded = crate::decode_image(bytes, budget)?;
    let png = crate::png::encode_png_rgba(
        decoded.width,
        decoded.height,
        &decoded.rgba,
        Some(decoded.dpi),
    )?;
    Ok(format_data_uri(ImageFormat::Png.mime_type(), &png))
}
