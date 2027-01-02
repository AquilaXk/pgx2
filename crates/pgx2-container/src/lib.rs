#![forbid(unsafe_code)]

//! IWA (`.pages`) ZIP/directory container topology, CRC32, and bounded DEFLATE codecs.

pub(crate) mod crc32_fast;
mod deflate;
mod plist;

#[doc(hidden)]
pub use crc32_fast::{crc32_ieee_fast as crc32_ieee, fnv1a_64};
#[doc(hidden)]
pub use deflate::deflate_raw_compress;
#[doc(hidden)]
pub use deflate::{inflate_raw_deflate, DeflateError};
#[doc(hidden)]
pub use plist::{update_properties_plist_xml, PropertiesPlistUpdates};

use pgx2_contracts::{BudgetViolation, ContainerFormatKind, SecurityBudget};
use pgx2_wire::{decode_iwa_objects_with_limit, encode_iwa_objects, ArchiveObject, WireError};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

#[doc(hidden)]
pub const MACOS_ALIAS_MAGIC: [u8; 16] = [
    0x62, 0x6F, 0x6F, 0x6B, 0x00, 0x00, 0x00, 0x00, 0x6D, 0x61, 0x72, 0x6B, 0x00, 0x00, 0x00, 0x00,
];

#[doc(hidden)]
pub const MAX_ZIP_ENTRIES: usize = 10_000;
#[doc(hidden)]
pub const MAX_ENTRY_BYTES: usize = 64 * 1024 * 1024;
#[doc(hidden)]
pub const MAX_TOTAL_BYTES: usize = 256 * 1024 * 1024;
#[doc(hidden)]
pub const MAX_ZIP_COMPRESSION_RATIO: usize = 100;
#[doc(hidden)]
pub const MAX_DIR_WALK_DEPTH: usize = 16;

static ATOMIC_SAVE_COUNTER: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
#[doc(hidden)]
pub enum ContainerTopology {
    FlatZip,
    NestedIndexZip,
    PackageDirectory,
}

#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
#[doc(hidden)]
pub enum ContainerError {
    MacOsAliasPlaceholder,
    EncryptedIwpv2 {
        pbkdf2_iterations: u32,
    },
    LegacyIwork09Unsupported,
    InvalidZipSignature,
    UnsupportedZipCompression {
        entry: String,
        method: u16,
    },
    DeflateCorrupt {
        entry: String,
        detail: DeflateError,
    },
    Crc32Mismatch {
        entry: String,
        expected: u32,
        actual: u32,
    },
    UnsafeEntryPath(String),
    ZipLimitExceeded(&'static str),
    MissingRequiredComponent(&'static str),
    Budget(BudgetViolation),
    Cancelled,
    IoError(String),
    Wire(WireError),
}

impl From<WireError> for ContainerError {
    fn from(e: WireError) -> Self {
        ContainerError::Wire(e)
    }
}

impl From<BudgetViolation> for ContainerError {
    fn from(b: BudgetViolation) -> Self {
        ContainerError::Budget(b)
    }
}

impl fmt::Display for ContainerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MacOsAliasPlaceholder => {
                write!(f, "input is a macOS alias or un-downloaded placeholder")
            }
            Self::EncryptedIwpv2 { pbkdf2_iterations } => write!(
                f,
                "password-encrypted .iwpv2 archive ({} PBKDF2 iterations)",
                pbkdf2_iterations
            ),
            Self::LegacyIwork09Unsupported => {
                write!(f, "legacy '09 XML .pages container requires migration")
            }
            Self::InvalidZipSignature => write!(f, "invalid ZIP archive signature"),
            Self::UnsupportedZipCompression { entry, method } => {
                write!(
                    f,
                    "unsupported ZIP compression method {} in entry '{}'",
                    method, entry
                )
            }
            Self::DeflateCorrupt { entry, detail } => {
                write!(f, "corrupt DEFLATE stream in entry '{}': {}", entry, detail)
            }
            Self::Crc32Mismatch {
                entry,
                expected,
                actual,
            } => write!(
                f,
                "CRC-32 mismatch in entry '{}': expected {:#010X}, got {:#010X}",
                entry, expected, actual
            ),
            Self::UnsafeEntryPath(path) => write!(f, "unsafe archive entry path '{}'", path),
            Self::ZipLimitExceeded(limit) => write!(f, "ZIP security limit exceeded: {}", limit),
            Self::MissingRequiredComponent(name) => {
                write!(f, "missing required .pages component '{}'", name)
            }
            Self::Budget(b) => write!(f, "container security budget violation: {}", b),
            Self::Cancelled => write!(f, "container operation cancelled"),
            Self::IoError(msg) => write!(f, "container I/O error: {}", msg),
            Self::Wire(e) => write!(f, "container wire error: {}", e),
        }
    }
}

impl std::error::Error for ContainerError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::DeflateCorrupt { detail, .. } => Some(detail),
            Self::Budget(b) => Some(b),
            Self::Wire(e) => Some(e),
            _ => None,
        }
    }
}

fn validate_safe_path(name: &str) -> Result<(), ContainerError> {
    if name.is_empty()
        || name.starts_with('/')
        || name.contains('\\')
        || name.contains(':')
        || name.bytes().any(|b| b == 0 || b < 0x20)
        || name.split('/').any(|seg| seg == ".." || seg == ".")
    {
        return Err(ContainerError::UnsafeEntryPath(name.to_string()));
    }
    Ok(())
}

fn check_zip_compression_ratio(comp_size: usize, uncomp_size: usize) -> Result<(), ContainerError> {
    if uncomp_size == 0 {
        return Ok(());
    }
    if comp_size == 0 {
        return Err(ContainerError::ZipLimitExceeded(
            "zero compressed size for non-empty entry",
        ));
    }
    if uncomp_size > 4096 && uncomp_size / comp_size > MAX_ZIP_COMPRESSION_RATIO {
        return Err(ContainerError::ZipLimitExceeded(
            "zip compression ratio exceeds 100:1",
        ));
    }
    Ok(())
}

fn find_eocd_offset(bytes: &[u8]) -> Option<usize> {
    if bytes.len() < 22 {
        return None;
    }
    let min_pos = bytes.len().saturating_sub(22 + 65_535);
    let mut i = bytes.len() - 22;
    loop {
        if bytes[i..i + 4] == [0x50, 0x4B, 0x05, 0x06] {
            let comment_len = u16::from_le_bytes([bytes[i + 20], bytes[i + 21]]) as usize;
            if i + 22 + comment_len == bytes.len() {
                return Some(i);
            }
        }
        if i == min_pos {
            break;
        }
        i -= 1;
    }
    None
}

fn decode_zip_entry_payload(
    name: &str,
    method: u16,
    raw_comp: &[u8],
    uncomp_size: usize,
    expected_crc: u32,
    budget: &SecurityBudget,
) -> Result<Vec<u8>, ContainerError> {
    budget.check_entry_bytes(uncomp_size)?;
    check_zip_compression_ratio(raw_comp.len(), uncomp_size)?;
    let payload = match method {
        0 => {
            if raw_comp.len() != uncomp_size {
                return Err(ContainerError::ZipLimitExceeded("stored size mismatch"));
            }
            raw_comp.to_vec()
        }
        8 => {
            let inflated = inflate_raw_deflate(
                raw_comp,
                uncomp_size,
                uncomp_size.min(budget.max_entry_bytes()),
            )
            .map_err(|detail| ContainerError::DeflateCorrupt {
                entry: name.to_string(),
                detail,
            })?;
            if inflated.len() != uncomp_size {
                return Err(ContainerError::DeflateCorrupt {
                    entry: name.to_string(),
                    detail: DeflateError::UnexpectedEof,
                });
            }
            inflated
        }
        other => {
            return Err(ContainerError::UnsupportedZipCompression {
                entry: name.to_string(),
                method: other,
            });
        }
    };
    let actual_crc = crc32_ieee(&payload);
    if actual_crc != expected_crc {
        return Err(ContainerError::Crc32Mismatch {
            entry: name.to_string(),
            expected: expected_crc,
            actual: actual_crc,
        });
    }
    Ok(payload)
}

#[derive(Debug, Clone)]
struct CdRecordMeta {
    name: String,
    method: u16,
    expected_crc: u32,
    comp_size: usize,
    uncomp_size: usize,
    local_off: usize,
    lfh_span_end: usize,
    data_start: usize,
}

#[derive(Debug, Clone, Copy, Default)]
struct Zip64ExtraValues {
    uncomp_size: Option<u64>,
    comp_size: Option<u64>,
    local_offset: Option<u64>,
    disk_start: Option<u32>,
}

fn read_le_u16_at(bytes: &[u8], off: usize) -> Result<u16, ContainerError> {
    let end = off
        .checked_add(2)
        .ok_or(ContainerError::InvalidZipSignature)?;
    if end > bytes.len() {
        return Err(ContainerError::InvalidZipSignature);
    }
    Ok(u16::from_le_bytes([bytes[off], bytes[off + 1]]))
}

fn read_le_u32_at(bytes: &[u8], off: usize) -> Result<u32, ContainerError> {
    let end = off
        .checked_add(4)
        .ok_or(ContainerError::InvalidZipSignature)?;
    if end > bytes.len() {
        return Err(ContainerError::InvalidZipSignature);
    }
    Ok(u32::from_le_bytes([
        bytes[off],
        bytes[off + 1],
        bytes[off + 2],
        bytes[off + 3],
    ]))
}

fn read_le_u64_at(bytes: &[u8], off: usize) -> Result<u64, ContainerError> {
    let end = off
        .checked_add(8)
        .ok_or(ContainerError::InvalidZipSignature)?;
    if end > bytes.len() {
        return Err(ContainerError::InvalidZipSignature);
    }
    Ok(u64::from_le_bytes([
        bytes[off],
        bytes[off + 1],
        bytes[off + 2],
        bytes[off + 3],
        bytes[off + 4],
        bytes[off + 5],
        bytes[off + 6],
        bytes[off + 7],
    ]))
}

fn parse_zip64_extra_field(
    extra: &[u8],
    need_uncomp: bool,
    need_comp: bool,
    need_offset: bool,
    need_disk: bool,
) -> Result<Zip64ExtraValues, ContainerError> {
    let mut vals = Zip64ExtraValues::default();
    let mut ep = 0usize;
    let mut found = false;

    while ep < extra.len() {
        if ep.checked_add(4).is_none_or(|e| e > extra.len()) {
            return Err(ContainerError::InvalidZipSignature);
        }
        let hdr_id = u16::from_le_bytes([extra[ep], extra[ep + 1]]);
        let dsz = u16::from_le_bytes([extra[ep + 2], extra[ep + 3]]) as usize;
        let data_start = ep + 4;
        let data_end = data_start
            .checked_add(dsz)
            .ok_or(ContainerError::InvalidZipSignature)?;
        if data_end > extra.len() {
            return Err(ContainerError::InvalidZipSignature);
        }

        if hdr_id == 0x0001 {
            found = true;
            let block = &extra[data_start..data_end];
            let mut p = 0usize;
            if need_uncomp {
                if p.checked_add(8).is_none_or(|e| e > block.len()) {
                    return Err(ContainerError::InvalidZipSignature);
                }
                vals.uncomp_size = Some(read_le_u64_at(block, p)?);
                p += 8;
            }
            if need_comp {
                if p.checked_add(8).is_none_or(|e| e > block.len()) {
                    return Err(ContainerError::InvalidZipSignature);
                }
                vals.comp_size = Some(read_le_u64_at(block, p)?);
                p += 8;
            }
            if need_offset {
                if p.checked_add(8).is_none_or(|e| e > block.len()) {
                    return Err(ContainerError::InvalidZipSignature);
                }
                vals.local_offset = Some(read_le_u64_at(block, p)?);
                p += 8;
            }
            if need_disk {
                if p.checked_add(4).is_none_or(|e| e > block.len()) {
                    return Err(ContainerError::InvalidZipSignature);
                }
                vals.disk_start = Some(read_le_u32_at(block, p)?);
                p += 4;
            }
            if !need_uncomp && !need_comp && !need_offset && !need_disk {
                if !matches!(block.len(), 0 | 8 | 16 | 20 | 24 | 28) {
                    return Err(ContainerError::InvalidZipSignature);
                }
                if block.len() >= 8 {
                    vals.uncomp_size = Some(read_le_u64_at(block, 0)?);
                }
                if block.len() >= 16 {
                    vals.comp_size = Some(read_le_u64_at(block, 8)?);
                }
                if block.len() >= 24 {
                    vals.local_offset = Some(read_le_u64_at(block, 16)?);
                }
            } else if p > block.len() {
                return Err(ContainerError::InvalidZipSignature);
            }
        }
        ep = data_end;
    }

    if (need_uncomp || need_comp || need_offset || need_disk) && !found {
        return Err(ContainerError::InvalidZipSignature);
    }
    Ok(vals)
}

fn parse_zip64_eocd(
    bytes: &[u8],
    eocd_pos: usize,
) -> Result<Option<(usize, usize, usize, usize)>, ContainerError> {
    if eocd_pos < 20 || bytes[eocd_pos - 20..eocd_pos - 16] != [0x50, 0x4B, 0x06, 0x07] {
        return Ok(None);
    }
    let loc_pos = eocd_pos - 20;
    let z64_disk = read_le_u32_at(bytes, loc_pos + 4)?;
    let z64_eocd_off_u64 = read_le_u64_at(bytes, loc_pos + 8)?;
    let total_disks = read_le_u32_at(bytes, loc_pos + 16)?;
    if z64_disk != 0 || total_disks > 1 {
        return Err(ContainerError::ZipLimitExceeded(
            "multi-disk ZIP64 unsupported",
        ));
    }
    let z64_off = usize::try_from(z64_eocd_off_u64)
        .map_err(|_| ContainerError::ZipLimitExceeded("ZIP64 EOCD offset overflow"))?;
    let z64_min_end = z64_off
        .checked_add(56)
        .ok_or(ContainerError::InvalidZipSignature)?;
    if z64_min_end > loc_pos || bytes[z64_off..z64_off + 4] != [0x50, 0x4B, 0x06, 0x06] {
        return Err(ContainerError::InvalidZipSignature);
    }
    let record_size_u64 = read_le_u64_at(bytes, z64_off + 4)?;
    if record_size_u64 < 44 {
        return Err(ContainerError::InvalidZipSignature);
    }
    let record_size = usize::try_from(record_size_u64)
        .map_err(|_| ContainerError::ZipLimitExceeded("ZIP64 EOCD size overflow"))?;
    let z64_end = z64_off
        .checked_add(12)
        .and_then(|v| v.checked_add(record_size))
        .ok_or(ContainerError::InvalidZipSignature)?;
    if z64_end > loc_pos {
        return Err(ContainerError::InvalidZipSignature);
    }
    let disk_no = read_le_u32_at(bytes, z64_off + 16)?;
    let cd_disk = read_le_u32_at(bytes, z64_off + 20)?;
    if disk_no != 0 || cd_disk != 0 {
        return Err(ContainerError::ZipLimitExceeded(
            "multi-disk ZIP64 unsupported",
        ));
    }
    let count_disk = read_le_u64_at(bytes, z64_off + 24)?;
    let count_total = read_le_u64_at(bytes, z64_off + 32)?;
    if count_disk != count_total {
        return Err(ContainerError::ZipLimitExceeded(
            "multi-disk ZIP64 count mismatch",
        ));
    }
    let cd_size_u64 = read_le_u64_at(bytes, z64_off + 40)?;
    let cd_offset_u64 = read_le_u64_at(bytes, z64_off + 48)?;

    let cd_count = usize::try_from(count_total)
        .map_err(|_| ContainerError::ZipLimitExceeded("ZIP64 entry count overflow"))?;
    let cd_size = usize::try_from(cd_size_u64)
        .map_err(|_| ContainerError::ZipLimitExceeded("ZIP64 CD size overflow"))?;
    let cd_offset = usize::try_from(cd_offset_u64)
        .map_err(|_| ContainerError::ZipLimitExceeded("ZIP64 CD offset overflow"))?;

    Ok(Some((cd_count, cd_size, cd_offset, z64_off)))
}

fn parse_and_validate_central_directory(
    bytes: &[u8],
    eocd_pos: usize,
    budget: &SecurityBudget,
) -> Result<Vec<CdRecordMeta>, ContainerError> {
    let z64 = parse_zip64_eocd(bytes, eocd_pos)?;
    let disk_no = read_le_u16_at(bytes, eocd_pos + 4)?;
    let cd_disk = read_le_u16_at(bytes, eocd_pos + 6)?;
    if (disk_no != 0 && !(z64.is_some() && disk_no == u16::MAX))
        || (cd_disk != 0 && !(z64.is_some() && cd_disk == u16::MAX))
    {
        return Err(ContainerError::ZipLimitExceeded(
            "multi-disk ZIP unsupported",
        ));
    }
    let cd_count_raw = read_le_u16_at(bytes, eocd_pos + 10)?;
    let cd_size_raw = read_le_u32_at(bytes, eocd_pos + 12)?;
    let cd_offset_raw = read_le_u32_at(bytes, eocd_pos + 16)?;

    let (cd_count, cd_size, cd_offset, cd_upper_bound) = match z64 {
        Some((z_cnt, z_sz, z_off, z64_eocd_pos)) => {
            if cd_count_raw != u16::MAX && (cd_count_raw as usize) != z_cnt {
                return Err(ContainerError::InvalidZipSignature);
            }
            if cd_size_raw != u32::MAX && (cd_size_raw as usize) != z_sz {
                return Err(ContainerError::InvalidZipSignature);
            }
            if cd_offset_raw != u32::MAX && (cd_offset_raw as usize) != z_off {
                return Err(ContainerError::InvalidZipSignature);
            }
            (z_cnt, z_sz, z_off, z64_eocd_pos)
        }
        None => {
            if cd_count_raw == u16::MAX || cd_size_raw == u32::MAX || cd_offset_raw == u32::MAX {
                return Err(ContainerError::InvalidZipSignature);
            }
            (
                cd_count_raw as usize,
                cd_size_raw as usize,
                cd_offset_raw as usize,
                eocd_pos,
            )
        }
    };

    budget.check_zip_entry_count(cd_count)?;
    let cd_end = cd_offset
        .checked_add(cd_size)
        .ok_or(ContainerError::InvalidZipSignature)?;
    if cd_end > cd_upper_bound || cd_end > bytes.len() {
        return Err(ContainerError::InvalidZipSignature);
    }

    let mut pos = cd_offset;
    let mut records = Vec::with_capacity(cd_count.min(4096));
    let mut seen_names = BTreeSet::new();
    let mut total_uncomp = 0usize;
    let mut parsed_cd_entries = 0usize;

    while pos < cd_end {
        if pos.checked_add(46).map(|e| e > cd_end).unwrap_or(true)
            || bytes[pos..pos + 4] != [0x50, 0x4B, 0x01, 0x02]
        {
            return Err(ContainerError::InvalidZipSignature);
        }
        parsed_cd_entries = parsed_cd_entries.saturating_add(1);
        budget.check_zip_entry_count(parsed_cd_entries)?;

        let gp_flags = read_le_u16_at(bytes, pos + 8)?;
        if (gp_flags & 0x0001) != 0 {
            return Err(ContainerError::ZipLimitExceeded(
                "ZIP traditional/AES GP bit encryption unsupported",
            ));
        }
        let method = read_le_u16_at(bytes, pos + 10)?;
        let expected_crc = read_le_u32_at(bytes, pos + 16)?;
        let comp_u32 = read_le_u32_at(bytes, pos + 20)?;
        let uncomp_u32 = read_le_u32_at(bytes, pos + 24)?;
        let name_len = read_le_u16_at(bytes, pos + 28)? as usize;
        let extra_len = read_le_u16_at(bytes, pos + 30)? as usize;
        let comment_len = read_le_u16_at(bytes, pos + 32)? as usize;
        let disk_start_u16 = read_le_u16_at(bytes, pos + 34)?;
        let local_u32 = read_le_u32_at(bytes, pos + 42)?;
        if disk_start_u16 != 0 && disk_start_u16 != u16::MAX {
            return Err(ContainerError::ZipLimitExceeded(
                "multi-disk ZIP entry unsupported",
            ));
        }
        pos += 46;

        let meta_tail = name_len
            .checked_add(extra_len)
            .and_then(|v| v.checked_add(comment_len))
            .and_then(|v| pos.checked_add(v))
            .ok_or(ContainerError::InvalidZipSignature)?;
        if meta_tail > cd_end {
            return Err(ContainerError::InvalidZipSignature);
        }

        let need_uncomp = uncomp_u32 == u32::MAX;
        let need_comp = comp_u32 == u32::MAX;
        let need_offset = local_u32 == u32::MAX;
        let need_disk = disk_start_u16 == u16::MAX;
        let ex_slice = &bytes[pos + name_len..pos + name_len + extra_len];
        let z64_ex =
            parse_zip64_extra_field(ex_slice, need_uncomp, need_comp, need_offset, need_disk)?;
        if z64_ex.disk_start.is_some_and(|d| d != 0) {
            return Err(ContainerError::ZipLimitExceeded(
                "multi-disk ZIP64 entry unsupported",
            ));
        }
        let uncomp_u64 = if need_uncomp {
            z64_ex
                .uncomp_size
                .ok_or(ContainerError::InvalidZipSignature)?
        } else {
            if let Some(ex_u) = z64_ex.uncomp_size {
                if ex_u != (uncomp_u32 as u64) {
                    return Err(ContainerError::InvalidZipSignature);
                }
            }
            uncomp_u32 as u64
        };
        let comp_u64 = if need_comp {
            z64_ex
                .comp_size
                .ok_or(ContainerError::InvalidZipSignature)?
        } else {
            if let Some(ex_c) = z64_ex.comp_size {
                if ex_c != (comp_u32 as u64) {
                    return Err(ContainerError::InvalidZipSignature);
                }
            }
            comp_u32 as u64
        };
        let local_u64 = if need_offset {
            z64_ex
                .local_offset
                .ok_or(ContainerError::InvalidZipSignature)?
        } else {
            if let Some(ex_o) = z64_ex.local_offset {
                if ex_o != (local_u32 as u64) {
                    return Err(ContainerError::InvalidZipSignature);
                }
            }
            local_u32 as u64
        };

        let uncomp_size = usize::try_from(uncomp_u64)
            .map_err(|_| ContainerError::ZipLimitExceeded("ZIP64 entry size overflow"))?;
        let comp_size = usize::try_from(comp_u64)
            .map_err(|_| ContainerError::ZipLimitExceeded("ZIP64 compressed size overflow"))?;
        let local_off = usize::try_from(local_u64)
            .map_err(|_| ContainerError::ZipLimitExceeded("ZIP64 local offset overflow"))?;

        let name = std::str::from_utf8(&bytes[pos..pos + name_len])
            .map_err(|_| ContainerError::InvalidZipSignature)?
            .to_string();
        pos = meta_tail;

        if name.ends_with('/') {
            let trimmed = name.trim_end_matches('/');
            if !trimmed.is_empty() {
                validate_safe_path(trimmed)?;
            }
            continue;
        }
        validate_safe_path(&name)?;
        if !seen_names.insert(name.clone()) {
            return Err(ContainerError::ZipLimitExceeded("duplicate ZIP entry path"));
        }

        budget.check_entry_bytes(uncomp_size)?;
        check_zip_compression_ratio(comp_size, uncomp_size)?;
        total_uncomp = total_uncomp
            .checked_add(uncomp_size)
            .ok_or(ContainerError::ZipLimitExceeded("total byte overflow"))?;
        budget.check_total_bytes(total_uncomp)?;

        if local_off
            .checked_add(30)
            .map(|e| e > cd_offset)
            .unwrap_or(true)
            || bytes[local_off..local_off + 4] != [0x50, 0x4B, 0x03, 0x04]
        {
            return Err(ContainerError::InvalidZipSignature);
        }
        let l_gp_flags = read_le_u16_at(bytes, local_off + 6)?;
        if (l_gp_flags & 0x0001) != 0 {
            return Err(ContainerError::ZipLimitExceeded(
                "LFH encrypted GP bit unsupported",
            ));
        }
        let l_method = read_le_u16_at(bytes, local_off + 8)?;
        if l_method != method {
            return Err(ContainerError::ZipLimitExceeded(
                "LFH/CD compression method mismatch",
            ));
        }
        let l_name_len = read_le_u16_at(bytes, local_off + 26)? as usize;
        let l_extra_len = read_le_u16_at(bytes, local_off + 28)? as usize;
        let l_name_end = local_off
            .checked_add(30)
            .and_then(|v| v.checked_add(l_name_len))
            .ok_or(ContainerError::InvalidZipSignature)?;
        let data_start = l_name_end
            .checked_add(l_extra_len)
            .ok_or(ContainerError::InvalidZipSignature)?;
        let lfh_span_end = data_start
            .checked_add(comp_size)
            .ok_or(ContainerError::InvalidZipSignature)?;
        if lfh_span_end > cd_offset || lfh_span_end > bytes.len() {
            return Err(ContainerError::InvalidZipSignature);
        }
        if (l_gp_flags & 0x0008) == 0 {
            let l_crc = read_le_u32_at(bytes, local_off + 14)?;
            let l_comp_u32 = read_le_u32_at(bytes, local_off + 18)?;
            let l_uncomp_u32 = read_le_u32_at(bytes, local_off + 22)?;
            let l_extra = &bytes[l_name_end..data_start];
            let l_z64_needed = l_comp_u32 == u32::MAX || l_uncomp_u32 == u32::MAX;
            let (l_comp, l_uncomp) = if l_z64_needed {
                let lz = parse_zip64_extra_field(l_extra, true, true, false, false)?;
                let lu =
                    usize::try_from(lz.uncomp_size.ok_or(ContainerError::InvalidZipSignature)?)
                        .map_err(|_| ContainerError::ZipLimitExceeded("ZIP64 LFH size overflow"))?;
                let lc = usize::try_from(lz.comp_size.ok_or(ContainerError::InvalidZipSignature)?)
                    .map_err(|_| ContainerError::ZipLimitExceeded("ZIP64 LFH size overflow"))?;
                (lc, lu)
            } else {
                (l_comp_u32 as usize, l_uncomp_u32 as usize)
            };
            if l_crc != expected_crc || l_comp != comp_size || l_uncomp != uncomp_size {
                return Err(ContainerError::ZipLimitExceeded(
                    "LFH/CD size or CRC mismatch",
                ));
            }
        }
        let l_name = std::str::from_utf8(&bytes[local_off + 30..l_name_end])
            .map_err(|_| ContainerError::InvalidZipSignature)?;
        if l_name != name {
            return Err(ContainerError::ZipLimitExceeded("LFH/CD filename mismatch"));
        }

        records.push(CdRecordMeta {
            name,
            method,
            expected_crc,
            comp_size,
            uncomp_size,
            local_off,
            lfh_span_end,
            data_start,
        });
    }

    if parsed_cd_entries != cd_count {
        return Err(ContainerError::InvalidZipSignature);
    }

    if records.len() > budget.max_zip_entries() {
        budget.check_zip_entry_count(records.len())?;
    }

    let mut spans: Vec<(usize, usize)> = records
        .iter()
        .map(|r| (r.local_off, r.lfh_span_end))
        .collect();
    spans.sort_unstable_by_key(|s| s.0);
    for pair in spans.windows(2) {
        if pair[0].1 > pair[1].0 {
            return Err(ContainerError::ZipLimitExceeded(
                "overlapping ZIP LFH entry spans",
            ));
        }
    }

    Ok(records)
}

fn read_zip_via_central_directory(
    bytes: &[u8],
    eocd_pos: usize,
    budget: &SecurityBudget,
) -> Result<Vec<(String, Vec<u8>)>, ContainerError> {
    let records = parse_and_validate_central_directory(bytes, eocd_pos, budget)?;
    let mut entries = Vec::with_capacity(records.len());
    for rec in records {
        let payload = decode_zip_entry_payload(
            &rec.name,
            rec.method,
            &bytes[rec.data_start..rec.data_start + rec.comp_size],
            rec.uncomp_size,
            rec.expected_crc,
            budget,
        )?;
        entries.push((rec.name, payload));
    }
    Ok(entries)
}

#[doc(hidden)]
pub fn read_zip_entries(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, ContainerError> {
    read_zip_entries_with_budget(bytes, &SecurityBudget::strict_default())
}

#[doc(hidden)]
pub fn read_zip_entries_with_budget(
    bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<Vec<(String, Vec<u8>)>, ContainerError> {
    budget.validate()?;
    if bytes.len() >= 16 && bytes[..16] == MACOS_ALIAS_MAGIC {
        return Err(ContainerError::MacOsAliasPlaceholder);
    }
    if bytes.len() < 22 || bytes[..4] != [0x50, 0x4B, 0x03, 0x04] {
        return Err(ContainerError::InvalidZipSignature);
    }
    if let Some(eocd_pos) = find_eocd_offset(bytes) {
        return read_zip_via_central_directory(bytes, eocd_pos, budget);
    }

    let mut pos = 0usize;
    let mut entries = Vec::new();
    let mut seen_names = BTreeSet::new();
    let mut seen_entries = 0usize;
    let mut total_bytes = 0usize;

    while pos + 4 <= bytes.len() {
        let sig = [bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]];
        if sig == [0x50, 0x4B, 0x01, 0x02] || sig == [0x50, 0x4B, 0x05, 0x06] {
            break;
        }
        if sig != [0x50, 0x4B, 0x03, 0x04] || pos + 30 > bytes.len() {
            return Err(ContainerError::InvalidZipSignature);
        }
        seen_entries = seen_entries.saturating_add(1);
        budget.check_zip_entry_count(seen_entries)?;

        let gp_flags = u16::from_le_bytes([bytes[pos + 6], bytes[pos + 7]]);
        if (gp_flags & 0x0001) != 0 {
            return Err(ContainerError::ZipLimitExceeded(
                "ZIP encrypted GP bit unsupported",
            ));
        }
        let method = u16::from_le_bytes([bytes[pos + 8], bytes[pos + 9]]);
        let expected_crc = u32::from_le_bytes([
            bytes[pos + 14],
            bytes[pos + 15],
            bytes[pos + 16],
            bytes[pos + 17],
        ]);
        let comp_u32 = read_le_u32_at(bytes, pos + 18)?;
        let uncomp_u32 = read_le_u32_at(bytes, pos + 22)?;
        let name_len = read_le_u16_at(bytes, pos + 26)? as usize;
        let extra_len = read_le_u16_at(bytes, pos + 28)? as usize;
        pos += 30;

        let header_end = name_len
            .checked_add(extra_len)
            .and_then(|v| pos.checked_add(v))
            .ok_or(ContainerError::InvalidZipSignature)?;
        if header_end > bytes.len() {
            return Err(ContainerError::InvalidZipSignature);
        }
        let (comp_size, uncomp_size) = if comp_u32 == u32::MAX || uncomp_u32 == u32::MAX {
            let lz = parse_zip64_extra_field(
                &bytes[pos + name_len..header_end],
                true,
                true,
                false,
                false,
            )?;
            let lu = usize::try_from(lz.uncomp_size.ok_or(ContainerError::InvalidZipSignature)?)
                .map_err(|_| ContainerError::ZipLimitExceeded("ZIP64 LFH size overflow"))?;
            let lc = usize::try_from(lz.comp_size.ok_or(ContainerError::InvalidZipSignature)?)
                .map_err(|_| ContainerError::ZipLimitExceeded("ZIP64 LFH size overflow"))?;
            (lc, lu)
        } else {
            (comp_u32 as usize, uncomp_u32 as usize)
        };
        let name = std::str::from_utf8(&bytes[pos..pos + name_len])
            .map_err(|_| ContainerError::InvalidZipSignature)?
            .to_string();
        pos = header_end;

        let data_end = pos
            .checked_add(comp_size)
            .ok_or(ContainerError::InvalidZipSignature)?;
        if data_end > bytes.len() {
            return Err(ContainerError::InvalidZipSignature);
        }
        let comp_slice = &bytes[pos..data_end];
        pos = data_end;

        if name.ends_with('/') {
            let trimmed = name.trim_end_matches('/');
            if !trimmed.is_empty() {
                validate_safe_path(trimmed)?;
            }
            continue;
        }
        validate_safe_path(&name)?;
        if !seen_names.insert(name.clone()) {
            return Err(ContainerError::ZipLimitExceeded("duplicate ZIP entry path"));
        }

        budget.check_entry_bytes(uncomp_size)?;
        check_zip_compression_ratio(comp_size, uncomp_size)?;
        total_bytes = total_bytes
            .checked_add(uncomp_size)
            .ok_or(ContainerError::ZipLimitExceeded("total byte overflow"))?;
        budget.check_total_bytes(total_bytes)?;

        let payload =
            decode_zip_entry_payload(&name, method, comp_slice, uncomp_size, expected_crc, budget)?;
        entries.push((name, payload));
    }

    Ok(entries)
}

#[doc(hidden)]
pub fn extract_quicklook_thumbnail(bytes: &[u8]) -> Result<Option<Vec<u8>>, ContainerError> {
    extract_quicklook_thumbnail_with_budget(bytes, &SecurityBudget::strict_default())
}

#[doc(hidden)]
pub fn extract_quicklook_thumbnail_with_budget(
    bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<Option<Vec<u8>>, ContainerError> {
    budget.validate()?;
    if bytes.len() >= 16 && bytes[..16] == MACOS_ALIAS_MAGIC {
        return Err(ContainerError::MacOsAliasPlaceholder);
    }
    if bytes.len() < 22 || bytes[..4] != [0x50, 0x4B, 0x03, 0x04] {
        return Err(ContainerError::InvalidZipSignature);
    }
    let is_thumb_name = |raw_name: &str| -> bool {
        let stripped = strip_single_bundle_prefix_path(raw_name);
        stripped.eq_ignore_ascii_case("QuickLook/Thumbnail.jpg")
            || stripped.eq_ignore_ascii_case("QuickLook/Preview.jpg")
            || stripped.eq_ignore_ascii_case("preview.jpg")
    };
    if let Some(eocd_pos) = find_eocd_offset(bytes) {
        let records = parse_and_validate_central_directory(bytes, eocd_pos, budget)?;
        for rec in records {
            if is_thumb_name(&rec.name) {
                let data = decode_zip_entry_payload(
                    &rec.name,
                    rec.method,
                    &bytes[rec.data_start..rec.data_start + rec.comp_size],
                    rec.uncomp_size,
                    rec.expected_crc,
                    budget,
                )?;
                return Ok(Some(data));
            }
        }
        return Ok(None);
    }
    let entries = read_zip_entries_with_budget(bytes, budget)?;
    Ok(entries
        .into_iter()
        .find(|(n, _)| is_thumb_name(n))
        .map(|(_, d)| d))
}

fn strip_single_bundle_prefix_path(name: &str) -> &str {
    if let Some((first, rest)) = name.split_once('/') {
        let fl = first.to_ascii_lowercase();
        if !rest.is_empty() && (fl.ends_with(".pages") || fl.ends_with(".template")) {
            return rest;
        }
    }
    name
}

#[doc(hidden)]
pub fn normalize_bundle_outer_entries(
    entries: Vec<(String, Vec<u8>)>,
) -> Result<Vec<(String, Vec<u8>)>, ContainerError> {
    let non_macosx: Vec<(String, Vec<u8>)> = entries
        .into_iter()
        .filter(|(n, _)| {
            !n.starts_with("__MACOSX/") && !n.ends_with("/.DS_Store") && n != ".DS_Store"
        })
        .collect();
    if non_macosx.is_empty() {
        return Ok(non_macosx);
    }

    let mut common_prefix: Option<String> = None;
    let mut all_share_bundle_dir = true;
    for (name, _) in &non_macosx {
        if let Some((first, rest)) = name.split_once('/') {
            let fl = first.to_ascii_lowercase();
            if !rest.is_empty() && (fl.ends_with(".pages") || fl.ends_with(".template")) {
                match &common_prefix {
                    None => common_prefix = Some(first.to_string()),
                    Some(prev) if prev == first => {}
                    Some(_) => {
                        all_share_bundle_dir = false;
                        break;
                    }
                }
            } else {
                all_share_bundle_dir = false;
                break;
            }
        } else {
            all_share_bundle_dir = false;
            break;
        }
    }

    if !all_share_bundle_dir {
        return Ok(non_macosx);
    }
    let Some(prefix) = common_prefix else {
        return Ok(non_macosx);
    };
    let strip_len = prefix.len() + 1;
    let mut seen = BTreeSet::new();
    let mut normalized = Vec::with_capacity(non_macosx.len());
    for (name, payload) in non_macosx {
        let stripped = name[strip_len..].to_string();
        validate_safe_path(&stripped)?;
        if !seen.insert(stripped.clone()) {
            return Err(ContainerError::ZipLimitExceeded(
                "duplicate normalized bundle path",
            ));
        }
        normalized.push((stripped, payload));
    }
    Ok(normalized)
}

#[doc(hidden)]
pub fn properties_plist_indicates_encrypted(plist_bytes: &[u8]) -> bool {
    if plist_bytes.starts_with(b"bplist00") {
        if let Some(key_pos) = find_subslice(plist_bytes, b"isEncrypted") {
            let has_09 = plist_bytes.contains(&0x09);
            let _ = key_pos;
            if has_09 && !plist_bytes.windows(12).any(|w| w == b"isEncrypted\x08") {
                return parse_bplist00_bool_key(plist_bytes, b"isEncrypted").unwrap_or(false);
            }
        }
        return false;
    }
    if let Ok(xml) = std::str::from_utf8(plist_bytes) {
        if let Some(idx) = xml.find("<key>isEncrypted</key>") {
            let tail = xml[idx + "<key>isEncrypted</key>".len()..].trim_start();
            if tail.starts_with("<true/>") || tail.starts_with("<true />") {
                return true;
            }
        }
    }
    false
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn parse_bplist00_bool_key(buf: &[u8], target_key: &[u8]) -> Option<bool> {
    if buf.len() < 40 || !buf.starts_with(b"bplist00") {
        return None;
    }
    let trailer = &buf[buf.len() - 32..];
    let offset_int_size = trailer[6] as usize;
    let obj_ref_size = trailer[7] as usize;
    if !(1..=8).contains(&offset_int_size) || !(1..=8).contains(&obj_ref_size) {
        return None;
    }
    let num_objects = u64::from_be_bytes([
        trailer[8],
        trailer[9],
        trailer[10],
        trailer[11],
        trailer[12],
        trailer[13],
        trailer[14],
        trailer[15],
    ]) as usize;
    let top_object = u64::from_be_bytes([
        trailer[16],
        trailer[17],
        trailer[18],
        trailer[19],
        trailer[20],
        trailer[21],
        trailer[22],
        trailer[23],
    ]) as usize;
    let offset_table_start = u64::from_be_bytes([
        trailer[24],
        trailer[25],
        trailer[26],
        trailer[27],
        trailer[28],
        trailer[29],
        trailer[30],
        trailer[31],
    ]) as usize;
    if num_objects == 0 || num_objects > 4096 || top_object >= num_objects {
        return None;
    }
    let table_bytes = num_objects.checked_mul(offset_int_size)?;
    let table_end = offset_table_start.checked_add(table_bytes)?;
    if table_end > buf.len() - 32 {
        return None;
    }

    let read_be_uint = |slice: &[u8]| -> usize {
        let mut acc = 0usize;
        for &b in slice {
            acc = (acc << 8) | (b as usize);
        }
        acc
    };
    let obj_offset = |idx: usize| -> Option<usize> {
        if idx >= num_objects {
            return None;
        }
        let p = offset_table_start + idx * offset_int_size;
        let off = read_be_uint(&buf[p..p + offset_int_size]);
        if off < offset_table_start {
            Some(off)
        } else {
            None
        }
    };
    let read_len = |pos: usize, low_nibble: u8| -> Option<(usize, usize)> {
        if low_nibble != 0x0F {
            return Some((low_nibble as usize, pos));
        }
        let int_hdr = *buf.get(pos)?;
        if (int_hdr & 0xF0) != 0x10 {
            return None;
        }
        let int_bytes = 1usize << (int_hdr & 0x0F);
        if int_bytes > 4 || pos + 1 + int_bytes > offset_table_start {
            return None;
        }
        Some((
            read_be_uint(&buf[pos + 1..pos + 1 + int_bytes]),
            pos + 1 + int_bytes,
        ))
    };

    let root_off = obj_offset(top_object)?;
    let root_hdr = *buf.get(root_off)?;
    if (root_hdr & 0xF0) != 0xD0 {
        return None;
    }
    let (pair_count, refs_start) = read_len(root_off + 1, root_hdr & 0x0F)?;
    let refs_bytes = pair_count.checked_mul(2)?.checked_mul(obj_ref_size)?;
    if refs_start.checked_add(refs_bytes)? > offset_table_start {
        return None;
    }

    for i in 0..pair_count {
        let kp = refs_start + i * obj_ref_size;
        let vp = refs_start + (pair_count + i) * obj_ref_size;
        let k_ref = read_be_uint(&buf[kp..kp + obj_ref_size]);
        let v_ref = read_be_uint(&buf[vp..vp + obj_ref_size]);
        let k_off = obj_offset(k_ref)?;
        let k_hdr = *buf.get(k_off)?;
        if (k_hdr & 0xF0) == 0x50 {
            let (slen, sstart) = read_len(k_off + 1, k_hdr & 0x0F)?;
            if sstart + slen <= offset_table_start && &buf[sstart..sstart + slen] == target_key {
                let v_off = obj_offset(v_ref)?;
                return match *buf.get(v_off)? {
                    0x09 => Some(true),
                    0x08 => Some(false),
                    _ => None,
                };
            }
        }
    }
    None
}

#[doc(hidden)]
pub fn read_stored_zip(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, ContainerError> {
    read_zip_entries(bytes)
}

#[doc(hidden)]
pub fn write_stored_zip(entries: &[(String, Vec<u8>)]) -> Result<Vec<u8>, ContainerError> {
    let refs: Vec<(&str, &[u8])> = entries
        .iter()
        .map(|(n, d)| (n.as_str(), d.as_slice()))
        .collect();
    write_stored_zip_slices(&refs)
}

/// Configuration options for pure-Rust ZIP / ZIP64 archive writing.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ZipWriteOptions {
    /// When `true`, encodes compressible entries with raw DEFLATE (method 8) and keeps Stored
    /// (method 0) whenever compression does not shrink the entry.
    pub compress: bool,
    /// When `true`, forces ZIP64 extra fields (`0x0001`), ZIP64 EOCD, and ZIP64 EOCD Locator
    /// even when sizes and counts fit in 32-bit / 16-bit headers.
    pub force_zip64: bool,
}

impl ZipWriteOptions {
    /// Stored-only deterministic ZIP writer options (default).
    pub const fn stored() -> Self {
        Self {
            compress: false,
            force_zip64: false,
        }
    }

    /// Deflate-compressed deterministic ZIP writer options.
    pub const fn deflated() -> Self {
        Self {
            compress: true,
            force_zip64: false,
        }
    }

    /// Enables or disables forced ZIP64 record emission.
    pub const fn with_force_zip64(mut self, force_zip64: bool) -> Self {
        self.force_zip64 = force_zip64;
        self
    }
}

fn should_skip_deflate_for_extension(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
        || lower.ends_with(".png")
        || lower.ends_with(".gif")
        || lower.ends_with(".webp")
        || lower.ends_with(".heic")
        || lower.ends_with(".heif")
        || lower.ends_with(".mp4")
        || lower.ends_with(".mov")
        || lower.ends_with(".zip")
        || lower.ends_with(".gz")
}

/// Writes a pure-Rust ZIP or ZIP64 archive with optional Deflate (method 8) compression.
#[doc(hidden)]
pub fn write_zip_slices_with_options(
    entries: &[(&str, &[u8])],
    options: ZipWriteOptions,
) -> Result<Vec<u8>, ContainerError> {
    let approx_total: usize = entries
        .iter()
        .map(|(n, d)| {
            n.len()
                .saturating_mul(2)
                .saturating_add(d.len())
                .saturating_add(96)
        })
        .sum();
    let mut out = Vec::with_capacity(approx_total.saturating_add(128));
    let mut central_dir = Vec::with_capacity(entries.len().saturating_mul(80));
    let mut archive_needs_zip64 = options.force_zip64 || entries.len() >= (u16::MAX as usize);

    for (name, data) in entries {
        validate_safe_path(name)?;
        let local_offset_u64 = out.len() as u64;
        let crc = crc32_ieee(data);
        let uncomp_len_u64 = data.len() as u64;

        let compressed_buf =
            if options.compress && data.len() >= 32 && !should_skip_deflate_for_extension(name) {
                let deflated = deflate_raw_compress(data);
                if deflated.len() < data.len() {
                    Some(deflated)
                } else {
                    None
                }
            } else {
                None
            };
        let (method, payload_bytes): (u16, &[u8]) = match compressed_buf.as_deref() {
            Some(c) => (8u16, c),
            None => (0u16, *data),
        };
        let comp_len_u64 = payload_bytes.len() as u64;

        let name_bytes = name.as_bytes();
        let name_len = u16::try_from(name_bytes.len())
            .map_err(|_| ContainerError::ZipLimitExceeded("filename exceeds u16"))?;

        let entry_size_z64 = options.force_zip64
            || uncomp_len_u64 >= (u32::MAX as u64)
            || comp_len_u64 >= (u32::MAX as u64);
        let entry_off_z64 = options.force_zip64 || local_offset_u64 >= (u32::MAX as u64);
        if entry_size_z64 || entry_off_z64 {
            archive_needs_zip64 = true;
        }
        let ver_needed: u16 = if entry_size_z64 || entry_off_z64 {
            45
        } else {
            20
        };

        let mut lfh_extra = Vec::new();
        let (lfh_comp_u32, lfh_uncomp_u32) = if entry_size_z64 {
            lfh_extra.extend_from_slice(&0x0001u16.to_le_bytes());
            lfh_extra.extend_from_slice(&16u16.to_le_bytes());
            lfh_extra.extend_from_slice(&uncomp_len_u64.to_le_bytes());
            lfh_extra.extend_from_slice(&comp_len_u64.to_le_bytes());
            (u32::MAX, u32::MAX)
        } else {
            (comp_len_u64 as u32, uncomp_len_u64 as u32)
        };

        out.extend_from_slice(&[0x50, 0x4B, 0x03, 0x04]);
        out.extend_from_slice(&ver_needed.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&lfh_comp_u32.to_le_bytes());
        out.extend_from_slice(&lfh_uncomp_u32.to_le_bytes());
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&(lfh_extra.len() as u16).to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(&lfh_extra);
        out.extend_from_slice(payload_bytes);

        let mut cd_extra = Vec::new();
        let mut cd_z64_payload = Vec::new();
        let cd_uncomp_u32 = if entry_size_z64 {
            cd_z64_payload.extend_from_slice(&uncomp_len_u64.to_le_bytes());
            u32::MAX
        } else {
            uncomp_len_u64 as u32
        };
        let cd_comp_u32 = if entry_size_z64 {
            cd_z64_payload.extend_from_slice(&comp_len_u64.to_le_bytes());
            u32::MAX
        } else {
            comp_len_u64 as u32
        };
        let cd_local_u32 = if entry_off_z64 {
            cd_z64_payload.extend_from_slice(&local_offset_u64.to_le_bytes());
            u32::MAX
        } else {
            local_offset_u64 as u32
        };
        if !cd_z64_payload.is_empty() {
            cd_extra.extend_from_slice(&0x0001u16.to_le_bytes());
            cd_extra.extend_from_slice(&(cd_z64_payload.len() as u16).to_le_bytes());
            cd_extra.extend_from_slice(&cd_z64_payload);
        }

        central_dir.extend_from_slice(&[0x50, 0x4B, 0x01, 0x02]);
        central_dir.extend_from_slice(&ver_needed.to_le_bytes());
        central_dir.extend_from_slice(&ver_needed.to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes());
        central_dir.extend_from_slice(&method.to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes());
        central_dir.extend_from_slice(&crc.to_le_bytes());
        central_dir.extend_from_slice(&cd_comp_u32.to_le_bytes());
        central_dir.extend_from_slice(&cd_uncomp_u32.to_le_bytes());
        central_dir.extend_from_slice(&name_len.to_le_bytes());
        central_dir.extend_from_slice(&(cd_extra.len() as u16).to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes());
        central_dir.extend_from_slice(&0u32.to_le_bytes());
        central_dir.extend_from_slice(&cd_local_u32.to_le_bytes());
        central_dir.extend_from_slice(name_bytes);
        central_dir.extend_from_slice(&cd_extra);
    }

    let cd_offset_u64 = out.len() as u64;
    let cd_size_u64 = central_dir.len() as u64;
    let count_u64 = entries.len() as u64;
    out.extend_from_slice(&central_dir);

    if cd_offset_u64 >= (u32::MAX as u64) || cd_size_u64 >= (u32::MAX as u64) {
        archive_needs_zip64 = true;
    }

    if archive_needs_zip64 {
        let z64_eocd_offset = out.len() as u64;
        out.extend_from_slice(&[0x50, 0x4B, 0x06, 0x06]);
        out.extend_from_slice(&44u64.to_le_bytes());
        out.extend_from_slice(&45u16.to_le_bytes());
        out.extend_from_slice(&45u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&count_u64.to_le_bytes());
        out.extend_from_slice(&count_u64.to_le_bytes());
        out.extend_from_slice(&cd_size_u64.to_le_bytes());
        out.extend_from_slice(&cd_offset_u64.to_le_bytes());

        out.extend_from_slice(&[0x50, 0x4B, 0x06, 0x07]);
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&z64_eocd_offset.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
    }

    let eocd_count = if options.force_zip64 || count_u64 >= (u16::MAX as u64) {
        u16::MAX
    } else {
        count_u64 as u16
    };
    let eocd_cd_size = if options.force_zip64 || cd_size_u64 >= (u32::MAX as u64) {
        u32::MAX
    } else {
        cd_size_u64 as u32
    };
    let eocd_cd_offset = if options.force_zip64 || cd_offset_u64 >= (u32::MAX as u64) {
        u32::MAX
    } else {
        cd_offset_u64 as u32
    };

    out.extend_from_slice(&[0x50, 0x4B, 0x05, 0x06]);
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&eocd_count.to_le_bytes());
    out.extend_from_slice(&eocd_count.to_le_bytes());
    out.extend_from_slice(&eocd_cd_size.to_le_bytes());
    out.extend_from_slice(&eocd_cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());

    Ok(out)
}

/// Writes a Deflate-compressed (method 8) pure-Rust ZIP archive, keeping Stored (method 0) for
/// entries that do not shrink.
#[doc(hidden)]
pub fn write_deflated_zip_slices(entries: &[(&str, &[u8])]) -> Result<Vec<u8>, ContainerError> {
    write_zip_slices_with_options(entries, ZipWriteOptions::deflated())
}

#[doc(hidden)]
pub fn write_stored_zip_slices(entries: &[(&str, &[u8])]) -> Result<Vec<u8>, ContainerError> {
    write_zip_slices_with_options(entries, ZipWriteOptions::stored())
}

/// Returns `true` when `bytes` begins with an LZFSE block magic (`bvxn`, `bvx-`, `bvx$`, `bvx2`, `bvx1`).
#[doc(hidden)]
pub fn is_lzfse_magic(bytes: &[u8]) -> bool {
    matches!(
        bytes.get(..4),
        Some(b"bvxn" | b"bvx-" | b"bvx$" | b"bvx2" | b"bvx1")
    )
}

/// Returns `true` when `path` identifies a non-rendering collaboration `.iwa` component
/// (`OperationStorage*.iwa` or `ActivityStream*.iwa`).
#[doc(hidden)]
pub fn is_non_rendering_collaboration_iwa(path: &str) -> bool {
    let file_name = path.rsplit('/').next().unwrap_or(path);
    let Some(stem) = file_name.strip_suffix(".iwa") else {
        return false;
    };
    stem == "OperationStorage"
        || stem.starts_with("OperationStorage-")
        || stem == "ActivityStream"
        || stem.starts_with("ActivityStream-")
}

/// Returns `true` when an `.iwa` component is a non-rendering collaboration stream encoded with
/// LZFSE framing and should be preserved in `raw_assets` so full-package Snappy scans skip it.
#[inline]
fn is_skipped_lzfse_collab_component(path: &str, bytes: &[u8]) -> bool {
    is_non_rendering_collaboration_iwa(path) && is_lzfse_magic(bytes)
}

#[derive(Debug, Clone)]
#[non_exhaustive]
#[doc(hidden)]
pub enum ComponentSlot {
    Clean(Vec<u8>),
    Decoded {
        original_bytes: Vec<u8>,
        objects: Vec<ArchiveObject>,
        dirty: bool,
    },
}

impl ComponentSlot {
    pub fn compressed_len_hint(&self) -> usize {
        match self {
            ComponentSlot::Clean(b) => b.len(),
            ComponentSlot::Decoded { original_bytes, .. } => original_bytes.len(),
        }
    }

    pub fn is_decoded(&self) -> bool {
        matches!(self, ComponentSlot::Decoded { .. })
    }

    pub fn ensure_decoded(&mut self) -> Result<&mut Vec<ArchiveObject>, ContainerError> {
        self.ensure_decoded_with_limit(pgx2_snappy::DEFAULT_MAX_STREAM_BYTES)
    }

    pub fn ensure_decoded_with_limit(
        &mut self,
        max_stream_bytes: usize,
    ) -> Result<&mut Vec<ArchiveObject>, ContainerError> {
        if let ComponentSlot::Clean(raw) = self {
            let objects = decode_iwa_objects_with_limit(raw, max_stream_bytes)?;
            let orig = std::mem::take(raw);
            *self = ComponentSlot::Decoded {
                original_bytes: orig,
                objects,
                dirty: false,
            };
        }
        match self {
            ComponentSlot::Decoded { objects, .. } => Ok(objects),
            ComponentSlot::Clean(_) => unreachable!(),
        }
    }

    pub fn decode_mut(&mut self) -> Result<&mut Vec<ArchiveObject>, ContainerError> {
        let _ = self.ensure_decoded()?;
        match self {
            ComponentSlot::Decoded { objects, dirty, .. } => {
                *dirty = true;
                Ok(objects)
            }
            ComponentSlot::Clean(_) => unreachable!(),
        }
    }

    pub fn is_dirty(&self) -> bool {
        match self {
            ComponentSlot::Clean(_) => false,
            ComponentSlot::Decoded { dirty, .. } => *dirty,
        }
    }

    pub fn to_iwa_bytes(&self) -> Vec<u8> {
        match self {
            ComponentSlot::Clean(raw) => raw.clone(),
            ComponentSlot::Decoded {
                original_bytes,
                objects,
                dirty,
            } => {
                if !*dirty {
                    original_bytes.clone()
                } else {
                    encode_iwa_objects(objects)
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
#[non_exhaustive]
#[doc(hidden)]
pub struct PagesPackage {
    pub topology: ContainerTopology,
    pub iwa_components: BTreeMap<String, ComponentSlot>,
    pub raw_assets: BTreeMap<String, Vec<u8>>,
}

impl PagesPackage {
    pub fn new(topology: ContainerTopology) -> Self {
        Self {
            topology,
            iwa_components: BTreeMap::new(),
            raw_assets: BTreeMap::new(),
        }
    }

    pub fn open_path(path: &Path) -> Result<Self, ContainerError> {
        Self::open_path_with_budget(path, &SecurityBudget::strict_default())
    }

    pub fn open_path_with_budget(
        path: &Path,
        budget: &SecurityBudget,
    ) -> Result<Self, ContainerError> {
        budget.validate()?;
        let meta =
            fs::symlink_metadata(path).map_err(|e| ContainerError::IoError(e.to_string()))?;
        if meta.file_type().is_symlink() {
            return Err(ContainerError::UnsafeEntryPath(
                path.to_string_lossy().into_owned(),
            ));
        }
        if meta.is_dir() {
            return Self::from_package_dir_with_budget(path, budget);
        }
        let bytes = fs::read(path).map_err(|e| ContainerError::IoError(e.to_string()))?;
        Self::from_zip_bytes_with_budget(&bytes, budget)
    }

    pub fn from_package_dir(dir: &Path) -> Result<Self, ContainerError> {
        Self::from_package_dir_with_budget(dir, &SecurityBudget::strict_default())
    }

    pub fn from_package_dir_with_budget(
        dir: &Path,
        budget: &SecurityBudget,
    ) -> Result<Self, ContainerError> {
        budget.validate()?;
        let nested_zip_path = dir.join("Index.zip");
        if let Ok(nmeta) = fs::symlink_metadata(&nested_zip_path) {
            if nmeta.file_type().is_symlink() {
                return Err(ContainerError::UnsafeEntryPath("Index.zip".to_string()));
            }
            if nmeta.is_file() {
                let index_bytes = fs::read(&nested_zip_path)
                    .map_err(|e| ContainerError::IoError(e.to_string()))?;
                let mut pkg = PagesPackage::new(ContainerTopology::NestedIndexZip);
                let mut file_count = 0usize;
                let mut total_bytes = 0usize;
                for (name, data) in read_zip_entries_with_budget(&index_bytes, budget)? {
                    file_count += 1;
                    total_bytes = total_bytes.saturating_add(data.len());
                    if name.ends_with(".iwa") && !is_skipped_lzfse_collab_component(&name, &data) {
                        pkg.iwa_components.insert(name, ComponentSlot::Clean(data));
                    } else {
                        pkg.raw_assets.insert(name, data);
                    }
                }
                collect_dir_assets(
                    dir,
                    dir,
                    &mut pkg,
                    true,
                    0,
                    &mut file_count,
                    &mut total_bytes,
                    budget,
                )?;
                if !pkg.iwa_components.contains_key("Index/Document.iwa") {
                    return Err(ContainerError::MissingRequiredComponent(
                        "Index/Document.iwa",
                    ));
                }
                return Ok(pkg);
            }
        }

        let mut pkg = PagesPackage::new(ContainerTopology::PackageDirectory);
        let mut file_count = 0usize;
        let mut total_bytes = 0usize;
        collect_dir_assets(
            dir,
            dir,
            &mut pkg,
            false,
            0,
            &mut file_count,
            &mut total_bytes,
            budget,
        )?;
        if !pkg.iwa_components.contains_key("Index/Document.iwa") {
            if pkg.raw_assets.contains_key("index.xml")
                || pkg.raw_assets.contains_key("index.xml.gz")
            {
                return Err(ContainerError::LegacyIwork09Unsupported);
            }
            return Err(ContainerError::MissingRequiredComponent(
                "Index/Document.iwa",
            ));
        }
        Ok(pkg)
    }

    pub fn from_zip_bytes(bytes: &[u8]) -> Result<Self, ContainerError> {
        Self::from_zip_bytes_with_budget(bytes, &SecurityBudget::strict_default())
    }

    pub fn from_zip_bytes_with_budget(
        bytes: &[u8],
        budget: &SecurityBudget,
    ) -> Result<Self, ContainerError> {
        budget.validate()?;
        let outer = read_zip_entries_with_budget(bytes, budget)?;
        Self::from_outer_entries_with_budget(outer, budget)
    }

    pub fn from_outer_entries(outer: Vec<(String, Vec<u8>)>) -> Result<Self, ContainerError> {
        Self::from_outer_entries_with_budget(outer, &SecurityBudget::strict_default())
    }

    pub fn from_outer_entries_with_budget(
        raw_outer: Vec<(String, Vec<u8>)>,
        budget: &SecurityBudget,
    ) -> Result<Self, ContainerError> {
        budget.validate()?;
        let outer = normalize_bundle_outer_entries(raw_outer)?;
        for (name, payload) in &outer {
            if name == ".iwpv2" || name.ends_with("/.iwpv2") {
                let iters = if payload.len() >= 8 {
                    u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]])
                } else {
                    0
                };
                return Err(ContainerError::EncryptedIwpv2 {
                    pbkdf2_iterations: iters,
                });
            }
        }
        for (name, payload) in &outer {
            if (name == "Metadata/Properties.plist" || name.ends_with("/Metadata/Properties.plist"))
                && properties_plist_indicates_encrypted(payload)
            {
                return Err(ContainerError::EncryptedIwpv2 {
                    pbkdf2_iterations: 100_000,
                });
            }
        }

        let has_flat_doc = outer.iter().any(|(n, _)| n == "Index/Document.iwa");
        let nested_index = outer.iter().find(|(n, _)| n == "Index.zip");
        let has_legacy_xml = outer
            .iter()
            .any(|(n, _)| n == "index.xml" || n == "index.xml.gz");

        if !has_flat_doc && nested_index.is_none() && has_legacy_xml {
            return Err(ContainerError::LegacyIwork09Unsupported);
        }

        let mut iwa_components = BTreeMap::new();
        let mut raw_assets = BTreeMap::new();
        let topology;

        if let Some((_, index_zip_bytes)) = nested_index {
            topology = ContainerTopology::NestedIndexZip;
            for (name, data) in read_zip_entries_with_budget(index_zip_bytes, budget)? {
                if name.ends_with(".iwa") && !is_skipped_lzfse_collab_component(&name, &data) {
                    iwa_components.insert(name, ComponentSlot::Clean(data));
                } else {
                    raw_assets.insert(name, data);
                }
            }
            for (name, data) in outer {
                if name != "Index.zip" {
                    raw_assets.insert(name, data);
                }
            }
        } else {
            topology = ContainerTopology::FlatZip;
            for (name, data) in outer {
                if name.starts_with("Index/")
                    && name.ends_with(".iwa")
                    && !is_skipped_lzfse_collab_component(&name, &data)
                {
                    iwa_components.insert(name, ComponentSlot::Clean(data));
                } else {
                    raw_assets.insert(name, data);
                }
            }
        }

        if !iwa_components.contains_key("Index/Document.iwa") {
            return Err(ContainerError::MissingRequiredComponent(
                "Index/Document.iwa",
            ));
        }

        Ok(Self {
            topology,
            iwa_components,
            raw_assets,
        })
    }

    pub fn quicklook_thumbnail(&self) -> Option<&[u8]> {
        self.raw_assets
            .get("QuickLook/Thumbnail.jpg")
            .or_else(|| self.raw_assets.get("QuickLook/Preview.jpg"))
            .or_else(|| self.raw_assets.get("preview.jpg"))
            .map(|v| v.as_slice())
    }

    /// Encodes all dirty IWA components and, when `Document.iwa` or `DocumentStylesheet.iwa` is
    /// dirty, synchronizes `Index/Metadata.iwa` (`last_object_identifier` and `Document`
    /// `external_references` to stylesheet styles) and `DocumentStylesheet.iwa` root references so
    /// Apple Pages 14.5 accepts newly synthesized styles on reopen.
    fn build_dirty_encoded_overrides<'a>(
        &'a self,
        override_iwa: Option<(&str, &[u8])>,
    ) -> Vec<(&'a str, Vec<u8>)> {
        let is_overridden = |name: &str| -> bool {
            override_iwa
                .map(|(ov_name, _)| ov_name == name)
                .unwrap_or(false)
        };

        let mut encoded_dirty: Vec<(&'a str, Vec<u8>)> = Vec::new();
        let mut ss_dirty = false;
        let mut max_oid = 0u64;
        let mut ss_root_id: Option<pgx2_wire::ObjectId> = None;
        let mut ss_all_ids: Vec<pgx2_wire::ObjectId> = Vec::new();

        for (name, slot) in &self.iwa_components {
            if let ComponentSlot::Decoded { objects, dirty, .. } = slot {
                for obj in objects {
                    if obj.id.0 > max_oid {
                        max_oid = obj.id.0;
                    }
                }
                if name == "Index/DocumentStylesheet.iwa" {
                    for obj in objects {
                        if obj.primary_type() == Some(401) && ss_root_id.is_none() {
                            ss_root_id = Some(obj.id);
                        }
                        ss_all_ids.push(obj.id);
                    }
                }
                if *dirty {
                    if name == "Index/DocumentStylesheet.iwa" {
                        ss_dirty = true;
                    }
                    if is_overridden(name.as_str()) {
                        continue;
                    }
                    if name == "Index/DocumentStylesheet.iwa" {
                        let mut synced = objects.clone();
                        if let Some(root_obj) =
                            synced.iter_mut().find(|o| o.primary_type() == Some(401))
                        {
                            let root_id = root_obj.id;
                            let refs: Vec<pgx2_wire::ObjectId> = ss_all_ids
                                .iter()
                                .copied()
                                .filter(|&id| id != root_id)
                                .collect();
                            root_obj.set_object_references(refs);
                        }
                        encoded_dirty.push((name.as_str(), encode_iwa_objects(&synced)));
                    } else {
                        encoded_dirty.push((name.as_str(), encode_iwa_objects(objects)));
                    }
                }
            }
        }

        if ss_dirty && !is_overridden("Index/Metadata.iwa") {
            if let Some((meta_key, meta_slot)) =
                self.iwa_components.get_key_value("Index/Metadata.iwa")
            {
                let mut meta_objs_opt = match meta_slot {
                    ComponentSlot::Decoded { objects, .. } => Some(objects.clone()),
                    ComponentSlot::Clean(raw) => pgx2_wire::decode_iwa_objects(raw).ok(),
                };
                if let Some(ref mut meta_objs) = meta_objs_opt {
                    let mut meta_changed = false;
                    if let Some(pkg_meta) = meta_objs
                        .iter_mut()
                        .find(|o| o.primary_type() == Some(11_006))
                    {
                        if let Some(msg) = pkg_meta.primary_message_mut() {
                            if max_oid > 0 && msg.get_varint(1).unwrap_or(0) < max_oid {
                                msg.set_varint(1, max_oid);
                                meta_changed = true;
                            }
                            if let Some(ss_cid) = ss_root_id {
                                let raw_comps: Vec<Vec<u8>> = msg
                                    .get_all_bytes(3)
                                    .into_iter()
                                    .map(|b| b.to_vec())
                                    .collect();
                                let mut updated_comps: Vec<Vec<u8>> =
                                    Vec::with_capacity(raw_comps.len());
                                let mut comps_changed = false;
                                for comp_bytes in raw_comps {
                                    if let Ok(mut ci) = pgx2_wire::RawMessage::decode(&comp_bytes) {
                                        let is_doc = ci
                                            .get_str(2)
                                            .ok()
                                            .flatten()
                                            .map(|s| s == "Document")
                                            .unwrap_or(false)
                                            || ci.get_varint(1) == Some(1);
                                        if is_doc {
                                            let mut ext_entries: Vec<Vec<u8>> = ci
                                                .get_all_bytes(6)
                                                .into_iter()
                                                .map(|b| b.to_vec())
                                                .collect();
                                            let mut existing_pairs: std::collections::BTreeSet<(
                                                u64,
                                                u64,
                                            )> = std::collections::BTreeSet::new();
                                            for eb in &ext_entries {
                                                if let Ok(em) = pgx2_wire::RawMessage::decode(eb) {
                                                    if let (Some(c), Some(o)) =
                                                        (em.get_varint(1), em.get_varint(2))
                                                    {
                                                        existing_pairs.insert((c, o));
                                                    }
                                                }
                                            }
                                            let mut added_any = false;
                                            for &oid in &ss_all_ids {
                                                if existing_pairs.insert((ss_cid.0, oid.0)) {
                                                    let mut em = pgx2_wire::RawMessage::default();
                                                    em.set_varint(1, ss_cid.0);
                                                    em.set_varint(2, oid.0);
                                                    ext_entries.push(em.encode());
                                                    added_any = true;
                                                }
                                            }
                                            if added_any {
                                                ci.replace_repeated_bytes(6, ext_entries);
                                                updated_comps.push(ci.encode());
                                                comps_changed = true;
                                                continue;
                                            }
                                        }
                                    }
                                    updated_comps.push(comp_bytes);
                                }
                                if comps_changed {
                                    msg.replace_repeated_bytes(3, updated_comps);
                                    meta_changed = true;
                                }
                            }
                        }
                    }
                    if meta_changed {
                        let new_meta_bytes = encode_iwa_objects(meta_objs);
                        if let Some(pos) = encoded_dirty
                            .iter()
                            .position(|(k, _)| *k == "Index/Metadata.iwa")
                        {
                            encoded_dirty[pos].1 = new_meta_bytes;
                        } else {
                            encoded_dirty.push((meta_key.as_str(), new_meta_bytes));
                        }
                    }
                }
            }
        }

        encoded_dirty
    }

    pub fn to_zip_entries(&self) -> Result<Vec<(String, Vec<u8>)>, ContainerError> {
        let encoded_dirty = self.build_dirty_encoded_overrides(None);
        let entry_bytes_for = |name: &str, slot: &ComponentSlot| -> Vec<u8> {
            if let Some((_, bytes)) = encoded_dirty.iter().find(|(k, _)| *k == name) {
                return bytes.clone();
            }
            slot.to_iwa_bytes()
        };
        match self.topology {
            ContainerTopology::FlatZip | ContainerTopology::PackageDirectory => {
                let mut entries = Vec::with_capacity(
                    self.iwa_components
                        .len()
                        .saturating_add(self.raw_assets.len()),
                );
                for (name, slot) in &self.iwa_components {
                    entries.push((name.clone(), entry_bytes_for(name.as_str(), slot)));
                }
                for (name, data) in &self.raw_assets {
                    entries.push((name.clone(), data.clone()));
                }
                Ok(entries)
            }
            ContainerTopology::NestedIndexZip => {
                let mut inner_entries = Vec::with_capacity(self.iwa_components.len());
                for (name, slot) in &self.iwa_components {
                    inner_entries.push((name.clone(), entry_bytes_for(name.as_str(), slot)));
                }
                let mut outer_entries = Vec::with_capacity(self.raw_assets.len() + 1);
                for (name, data) in &self.raw_assets {
                    if is_skipped_lzfse_collab_component(name, data) {
                        inner_entries.push((name.clone(), data.clone()));
                    } else {
                        outer_entries.push((name.clone(), data.clone()));
                    }
                }
                let inner_zip = write_stored_zip(&inner_entries)?;
                outer_entries.insert(0, ("Index.zip".to_string(), inner_zip));
                Ok(outer_entries)
            }
        }
    }

    pub fn to_zip_bytes(&self) -> Result<Vec<u8>, ContainerError> {
        self.to_zip_bytes_with_override(None)
    }

    pub fn to_zip_bytes_with_override(
        &self,
        override_iwa: Option<(&str, &[u8])>,
    ) -> Result<Vec<u8>, ContainerError> {
        self.to_zip_bytes_with_options(override_iwa, ZipWriteOptions::stored())
    }

    /// Serializes this package to a compact Deflate-compressed `.pages` ZIP archive.
    #[doc(hidden)]
    pub fn to_compressed_zip_bytes(&self) -> Result<Vec<u8>, ContainerError> {
        self.to_zip_bytes_with_options(None, ZipWriteOptions::deflated())
    }

    /// Serializes this package to a ZIP or ZIP64 archive with configurable compression and ZIP64
    /// options.
    #[doc(hidden)]
    pub fn to_zip_bytes_with_options(
        &self,
        override_iwa: Option<(&str, &[u8])>,
        options: ZipWriteOptions,
    ) -> Result<Vec<u8>, ContainerError> {
        let encoded_dirty = self.build_dirty_encoded_overrides(override_iwa);
        fn lookup_iwa_slice<'a>(
            name: &str,
            slot: &'a ComponentSlot,
            override_iwa: Option<(&str, &'a [u8])>,
            encoded_dirty: &'a [(&str, Vec<u8>)],
        ) -> &'a [u8] {
            if let Some((ov_name, ov_bytes)) = override_iwa {
                if name == ov_name {
                    return ov_bytes;
                }
            }
            if let Some((_, b)) = encoded_dirty.iter().find(|(k, _)| *k == name) {
                return b.as_slice();
            }
            match slot {
                ComponentSlot::Clean(raw) => raw.as_slice(),
                ComponentSlot::Decoded { original_bytes, .. } => original_bytes.as_slice(),
            }
        }

        match self.topology {
            ContainerTopology::FlatZip | ContainerTopology::PackageDirectory => {
                let mut refs: Vec<(&str, &[u8])> = Vec::with_capacity(
                    self.iwa_components
                        .len()
                        .saturating_add(self.raw_assets.len()),
                );
                for (name, slot) in &self.iwa_components {
                    refs.push((
                        name.as_str(),
                        lookup_iwa_slice(name.as_str(), slot, override_iwa, &encoded_dirty),
                    ));
                }
                for (name, data) in &self.raw_assets {
                    refs.push((name.as_str(), data.as_slice()));
                }
                write_zip_slices_with_options(&refs, options)
            }
            ContainerTopology::NestedIndexZip => {
                let mut inner_refs: Vec<(&str, &[u8])> =
                    Vec::with_capacity(self.iwa_components.len());
                for (name, slot) in &self.iwa_components {
                    inner_refs.push((
                        name.as_str(),
                        lookup_iwa_slice(name.as_str(), slot, override_iwa, &encoded_dirty),
                    ));
                }
                let mut outer_tail: Vec<(&str, &[u8])> = Vec::with_capacity(self.raw_assets.len());
                for (name, data) in &self.raw_assets {
                    if is_skipped_lzfse_collab_component(name, data) {
                        inner_refs.push((name.as_str(), data.as_slice()));
                    } else {
                        outer_tail.push((name.as_str(), data.as_slice()));
                    }
                }
                let inner_zip = write_zip_slices_with_options(&inner_refs, options)?;
                let mut outer_refs: Vec<(&str, &[u8])> = Vec::with_capacity(outer_tail.len() + 1);
                outer_refs.push(("Index.zip", inner_zip.as_slice()));
                outer_refs.extend(outer_tail);
                write_zip_slices_with_options(&outer_refs, options)
            }
        }
    }

    /// Updates or inserts `Metadata/Properties.plist` in `raw_assets` using canonical XML plist
    /// serialization bounded by `budget`.
    #[doc(hidden)]
    pub fn sync_properties_plist(
        &mut self,
        updates: &PropertiesPlistUpdates,
        budget: &SecurityBudget,
    ) -> Result<(), ContainerError> {
        let existing = self
            .raw_assets
            .get("Metadata/Properties.plist")
            .map(Vec::as_slice);
        let refreshed = update_properties_plist_xml(existing, updates, budget)?;
        self.raw_assets
            .insert("Metadata/Properties.plist".to_string(), refreshed);
        Ok(())
    }

    pub fn save_zip_atomic(&self, dst: &Path) -> Result<(), ContainerError> {
        let zip_bytes = self.to_zip_bytes()?;
        let pid = std::process::id();
        let seq = ATOMIC_SAVE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let base = dst
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("document.pages");
        let tmp_name = format!(".{}.{}.{}.pgx2.tmp", base, pid, seq);
        let tmp_path = dst.with_file_name(tmp_name);

        let write_result = (|| -> Result<(), ContainerError> {
            let mut f = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp_path)
                .map_err(|e| ContainerError::IoError(e.to_string()))?;
            f.write_all(&zip_bytes)
                .map_err(|e| ContainerError::IoError(e.to_string()))?;
            f.sync_all()
                .map_err(|e| ContainerError::IoError(e.to_string()))?;
            Ok(())
        })();
        if let Err(err) = write_result {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }

        if let Err(e) = fs::rename(&tmp_path, dst) {
            let _ = fs::remove_file(&tmp_path);
            return Err(ContainerError::IoError(e.to_string()));
        }

        let verify_bytes = fs::read(dst).map_err(|e| ContainerError::IoError(e.to_string()))?;
        if verify_bytes.len() != zip_bytes.len() || find_eocd_offset(&verify_bytes).is_none() {
            return Err(ContainerError::IoError(
                "post-save atomic ZIP read-back verification failed".to_string(),
            ));
        }
        Ok(())
    }

    /// Atomically writes this package as a `.pages/` directory bundle under `SecurityBudget::strict_default`.
    pub fn save_package_dir_atomic(&self, dst: &Path) -> Result<(), ContainerError> {
        self.save_package_dir_atomic_with_budget(dst, &SecurityBudget::strict_default())
    }

    /// Atomically writes this package as a `.pages/` directory bundle with symlink and depth checks.
    ///
    /// Mirrors [`Self::from_package_dir_with_budget`]: writes flat `Index/*.iwa` components and
    /// raw assets into a unique sibling staging directory, enforces entry count, byte size,
    /// case-insensitive path uniqueness, and [`MAX_DIR_WALK_DEPTH`], swaps the staging directory
    /// into `dst`, and verifies read-back before removing any previous bundle.
    pub fn save_package_dir_atomic_with_budget(
        &self,
        dst: &Path,
        budget: &SecurityBudget,
    ) -> Result<(), ContainerError> {
        budget.validate()?;
        if !self.iwa_components.contains_key("Index/Document.iwa") {
            return Err(ContainerError::MissingRequiredComponent(
                "Index/Document.iwa",
            ));
        }

        let dst_existed_as_dir = match fs::symlink_metadata(dst) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(ContainerError::UnsafeEntryPath(
                        dst.to_string_lossy().into_owned(),
                    ));
                }
                if !meta.is_dir() {
                    return Err(ContainerError::IoError(
                        "destination exists and is not a directory".to_string(),
                    ));
                }
                true
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(e) => return Err(ContainerError::IoError(e.to_string())),
        };

        let mut entries: Vec<(String, Vec<u8>)> = Vec::with_capacity(
            self.iwa_components
                .len()
                .saturating_add(self.raw_assets.len()),
        );
        for (name, slot) in &self.iwa_components {
            entries.push((name.clone(), slot.to_iwa_bytes()));
        }
        for (name, data) in &self.raw_assets {
            entries.push((name.clone(), data.clone()));
        }
        validate_package_dir_entries(&entries, budget)?;

        let pid = std::process::id();
        let seq = ATOMIC_SAVE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let base = dst
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty() && *s != "." && *s != "..")
            .ok_or_else(|| ContainerError::UnsafeEntryPath(dst.to_string_lossy().into_owned()))?;
        let stage_path = dst.with_file_name(format!(".{}.{}.{}.pgx2.stage", base, pid, seq));

        fs::create_dir(&stage_path).map_err(|e| ContainerError::IoError(e.to_string()))?;

        let write_result = (|| -> Result<(), ContainerError> {
            for (rel_name, payload) in &entries {
                let mut cur = stage_path.clone();
                let segments: Vec<&str> = rel_name.split('/').collect();
                for dir_seg in &segments[..segments.len().saturating_sub(1)] {
                    cur.push(dir_seg);
                    ensure_safe_stage_subdir(&cur)?;
                }
                let file_seg = segments
                    .last()
                    .ok_or_else(|| ContainerError::UnsafeEntryPath(rel_name.clone()))?;
                cur.push(file_seg);
                if let Ok(meta) = fs::symlink_metadata(&cur) {
                    if meta.file_type().is_symlink() {
                        return Err(ContainerError::UnsafeEntryPath(rel_name.clone()));
                    }
                    return Err(ContainerError::ZipLimitExceeded(
                        "duplicate package directory entry",
                    ));
                }
                let mut f = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&cur)
                    .map_err(|e| ContainerError::IoError(e.to_string()))?;
                f.write_all(payload)
                    .map_err(|e| ContainerError::IoError(e.to_string()))?;
                f.sync_all()
                    .map_err(|e| ContainerError::IoError(e.to_string()))?;
            }
            Ok(())
        })();
        if let Err(err) = write_result {
            let _ = fs::remove_dir_all(&stage_path);
            return Err(err);
        }

        let backup_path = if dst_existed_as_dir {
            let bak_seq = ATOMIC_SAVE_COUNTER.fetch_add(1, Ordering::Relaxed);
            let bak = dst.with_file_name(format!(".{}.{}.{}.pgx2.bak", base, pid, bak_seq));
            if let Err(e) = fs::rename(dst, &bak) {
                let _ = fs::remove_dir_all(&stage_path);
                return Err(ContainerError::IoError(e.to_string()));
            }
            Some(bak)
        } else {
            None
        };

        if let Err(e) = fs::rename(&stage_path, dst) {
            let _ = fs::remove_dir_all(&stage_path);
            if let Some(ref bak) = backup_path {
                let _ = fs::rename(bak, dst);
            }
            return Err(ContainerError::IoError(e.to_string()));
        }

        let verified = Self::from_package_dir_with_budget(dst, budget);
        match verified {
            Ok(_) => {
                if let Some(ref bak) = backup_path {
                    let _ = fs::remove_dir_all(bak);
                }
                Ok(())
            }
            Err(err) => {
                if let Some(ref bak) = backup_path {
                    let _ = fs::remove_dir_all(dst);
                    let _ = fs::rename(bak, dst);
                }
                Err(err)
            }
        }
    }
}

fn validate_package_dir_entries(
    entries: &[(String, Vec<u8>)],
    budget: &SecurityBudget,
) -> Result<(), ContainerError> {
    budget.check_zip_entry_count(entries.len())?;
    let mut seen_ci: BTreeSet<String> = BTreeSet::new();
    let mut total_bytes: usize = 0;

    for (name, payload) in entries {
        validate_safe_path(name)?;
        let depth = name.bytes().filter(|&b| b == b'/').count();
        if depth > MAX_DIR_WALK_DEPTH {
            return Err(ContainerError::ZipLimitExceeded(
                "package directory depth limit",
            ));
        }
        let lower = name.to_ascii_lowercase();
        if !seen_ci.insert(lower) {
            return Err(ContainerError::ZipLimitExceeded(
                "duplicate package directory entry path",
            ));
        }
        budget.check_entry_bytes(payload.len())?;
        total_bytes =
            total_bytes
                .checked_add(payload.len())
                .ok_or(ContainerError::ZipLimitExceeded(
                    "total directory bytes overflow",
                ))?;
        budget.check_total_bytes(total_bytes)?;
    }
    Ok(())
}

fn ensure_safe_stage_subdir(path: &Path) -> Result<(), ContainerError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(ContainerError::UnsafeEntryPath(
                    path.to_string_lossy().into_owned(),
                ));
            }
            if !meta.is_dir() {
                return Err(ContainerError::UnsafeEntryPath(
                    path.to_string_lossy().into_owned(),
                ));
            }
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir(path).map_err(|err| ContainerError::IoError(err.to_string()))
        }
        Err(e) => Err(ContainerError::IoError(e.to_string())),
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_dir_assets(
    root: &Path,
    cur: &Path,
    pkg: &mut PagesPackage,
    skip_index_zip: bool,
    depth: usize,
    file_count: &mut usize,
    total_bytes: &mut usize,
    budget: &SecurityBudget,
) -> Result<(), ContainerError> {
    if depth > MAX_DIR_WALK_DEPTH {
        return Err(ContainerError::ZipLimitExceeded(
            "package directory depth limit",
        ));
    }
    let entries = fs::read_dir(cur).map_err(|e| ContainerError::IoError(e.to_string()))?;
    for ent in entries {
        let ent = ent.map_err(|e| ContainerError::IoError(e.to_string()))?;
        let p = ent.path();
        let meta = fs::symlink_metadata(&p).map_err(|e| ContainerError::IoError(e.to_string()))?;
        if meta.file_type().is_symlink() {
            return Err(ContainerError::UnsafeEntryPath(
                p.to_string_lossy().into_owned(),
            ));
        }
        if meta.is_dir() {
            collect_dir_assets(
                root,
                &p,
                pkg,
                skip_index_zip,
                depth + 1,
                file_count,
                total_bytes,
                budget,
            )?;
        } else if meta.is_file() {
            let rel = p
                .strip_prefix(root)
                .map_err(|e| ContainerError::IoError(e.to_string()))?;
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            if skip_index_zip && rel_str == "Index.zip" {
                continue;
            }
            validate_safe_path(&rel_str)?;
            *file_count = file_count
                .checked_add(1)
                .ok_or(ContainerError::ZipLimitExceeded("file count overflow"))?;
            budget.check_zip_entry_count(*file_count)?;

            let fsize = usize::try_from(meta.len())
                .map_err(|_| ContainerError::ZipLimitExceeded("file size overflow"))?;
            budget.check_entry_bytes(fsize)?;
            *total_bytes =
                total_bytes
                    .checked_add(fsize)
                    .ok_or(ContainerError::ZipLimitExceeded(
                        "total directory bytes overflow",
                    ))?;
            budget.check_total_bytes(*total_bytes)?;

            let data = fs::read(&p).map_err(|e| ContainerError::IoError(e.to_string()))?;
            budget.check_entry_bytes(data.len())?;

            if rel_str == ".iwpv2" {
                let iters = if data.len() >= 8 {
                    u32::from_le_bytes([data[4], data[5], data[6], data[7]])
                } else {
                    0
                };
                return Err(ContainerError::EncryptedIwpv2 {
                    pbkdf2_iterations: iters,
                });
            }
            if rel_str == "Metadata/Properties.plist" && properties_plist_indicates_encrypted(&data)
            {
                return Err(ContainerError::EncryptedIwpv2 {
                    pbkdf2_iterations: 100_000,
                });
            }
            if rel_str.starts_with("Index/")
                && rel_str.ends_with(".iwa")
                && !is_skipped_lzfse_collab_component(&rel_str, &data)
            {
                pkg.iwa_components
                    .insert(rel_str, ComponentSlot::Clean(data));
            } else {
                pkg.raw_assets.insert(rel_str, data);
            }
        }
    }
    Ok(())
}

mod facade_exports {
    use super::*;

    pub fn classify_container_bytes(bytes: &[u8]) -> Result<ContainerFormatKind, ContainerError> {
        classify_container_bytes_with_budget(bytes, &SecurityBudget::strict_default())
    }

    pub fn classify_container_path(path: &Path) -> Result<ContainerFormatKind, ContainerError> {
        let meta =
            fs::symlink_metadata(path).map_err(|e| ContainerError::IoError(e.to_string()))?;
        if meta.file_type().is_symlink() {
            return Err(ContainerError::UnsafeEntryPath(
                path.to_string_lossy().into_owned(),
            ));
        }
        if meta.is_dir() {
            if path.join(".iwpv2").is_file() {
                return Ok(ContainerFormatKind::EncryptedIwpv2PackageDir);
            }
            let plist_path = path.join("Metadata").join("Properties.plist");
            if plist_path.is_file() {
                if let Ok(pb) = fs::read(&plist_path) {
                    if properties_plist_indicates_encrypted(&pb) {
                        return Ok(ContainerFormatKind::EncryptedIwpv2PackageDir);
                    }
                }
            }
            if path.join("Index.zip").is_file() {
                return Ok(ContainerFormatKind::ModernIwaNestedZip);
            }
            if path.join("Index").join("Document.iwa").is_file() {
                return Ok(ContainerFormatKind::ModernIwaPackageDir);
            }
            if path.join("index.xml.gz").is_file() || path.join("index.xml").is_file() {
                return Ok(ContainerFormatKind::LegacyPages09PackageDir);
            }
            return Ok(ContainerFormatKind::UnknownBinary);
        }
        let bytes = fs::read(path).map_err(|e| ContainerError::IoError(e.to_string()))?;
        classify_container_bytes(&bytes)
    }
}

pub use facade_exports::{classify_container_bytes, classify_container_path};

#[doc(hidden)]
pub fn classify_container_bytes_with_budget(
    bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<ContainerFormatKind, ContainerError> {
    budget.validate()?;
    if bytes.len() >= 16 && bytes[..16] == MACOS_ALIAS_MAGIC {
        return Ok(ContainerFormatKind::MacOsAlias);
    }
    if bytes.len() < 22 || bytes[..4] != [0x50, 0x4B, 0x03, 0x04] {
        return Ok(ContainerFormatKind::UnknownBinary);
    }
    let raw_entries = read_zip_entries_with_budget(bytes, budget)?;
    let entries = normalize_bundle_outer_entries(raw_entries)?;
    for (name, payload) in &entries {
        if name == ".iwpv2" || name.ends_with("/.iwpv2") {
            let ver = if payload.len() >= 2 {
                u16::from_le_bytes([payload[0], payload[1]])
            } else {
                2
            };
            if ver == 1 {
                return Ok(ContainerFormatKind::EncryptedLegacy09Zip);
            }
            return Ok(ContainerFormatKind::EncryptedIwpv2Zip);
        }
    }
    for (name, payload) in &entries {
        if (name == "Metadata/Properties.plist" || name.ends_with("/Metadata/Properties.plist"))
            && properties_plist_indicates_encrypted(payload)
        {
            return Ok(ContainerFormatKind::EncryptedIwpv2Zip);
        }
    }
    if entries.iter().any(|(n, _)| n == "Index.zip") {
        return Ok(ContainerFormatKind::ModernIwaNestedZip);
    }
    if entries.iter().any(|(n, _)| n == "Index/Document.iwa") {
        return Ok(ContainerFormatKind::ModernIwaFlatZip);
    }
    if entries
        .iter()
        .any(|(n, _)| n == "index.xml.gz" || n.ends_with("/index.xml.gz"))
    {
        return Ok(ContainerFormatKind::LegacyPages09XmlGzZip);
    }
    if entries
        .iter()
        .any(|(n, _)| n == "index.xml" || n.ends_with("/index.xml"))
    {
        return Ok(ContainerFormatKind::LegacyPages09XmlZip);
    }
    Ok(ContainerFormatKind::UnknownBinary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slice_by_4_crc32_matches_ieee_standard_check_value() {
        assert_eq!(crc32_ieee(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32_ieee(b""), 0x0000_0000);
        assert_eq!(crc32_ieee(b"pgx2-pure-rust-iwa-pages"), 0x4CB7_399D);
    }

    #[test]
    fn deflate_fixed_and_stored_blocks_inflate_accurately() {
        let raw_stored = [0x01u8, 0x05, 0x00, 0xFA, 0xFF, b'p', b'g', b'x', b'2', b'!'];
        let out = inflate_raw_deflate(&raw_stored, 5, 1024).unwrap();
        assert_eq!(out, b"pgx2!");

        let fixed_hello = [
            0xF3u8, 0x48, 0xCD, 0xC9, 0xC9, 0x57, 0x28, 0xCF, 0x2F, 0xCA, 0x49, 0x01, 0x00,
        ];
        let out2 = inflate_raw_deflate(&fixed_hello, 11, 1024).unwrap();
        assert_eq!(out2, b"Hello world");
    }

    #[test]
    fn detects_alias_iwpv2_legacy_and_nested_index_zip() {
        let mut alias = Vec::from(MACOS_ALIAS_MAGIC);
        alias.extend_from_slice(&[0u8; 16]);
        assert_eq!(
            PagesPackage::from_zip_bytes(&alias).unwrap_err(),
            ContainerError::MacOsAliasPlaceholder
        );
        assert_eq!(
            classify_container_bytes(&alias).unwrap(),
            ContainerFormatKind::MacOsAlias
        );

        let mut verifier = vec![0u8; 104];
        verifier[0..2].copy_from_slice(&2u16.to_le_bytes());
        verifier[2..4].copy_from_slice(&1u16.to_le_bytes());
        verifier[4..8].copy_from_slice(&100_000u32.to_le_bytes());
        let enc_zip = write_stored_zip(&[(".iwpv2".to_string(), verifier)]).unwrap();
        assert_eq!(
            PagesPackage::from_zip_bytes(&enc_zip).unwrap_err(),
            ContainerError::EncryptedIwpv2 {
                pbkdf2_iterations: 100_000
            }
        );
        assert_eq!(
            classify_container_bytes(&enc_zip).unwrap(),
            ContainerFormatKind::EncryptedIwpv2Zip
        );

        let mut pkg = PagesPackage::new(ContainerTopology::NestedIndexZip);
        let dummy_obj = ArchiveObject::new_single(
            pgx2_wire::ObjectId(1),
            10_000,
            vec![1, 0, 5],
            pgx2_wire::RawMessage::default(),
        );
        pkg.iwa_components.insert(
            "Index/Document.iwa".to_string(),
            ComponentSlot::Clean(encode_iwa_objects(&[dummy_obj])),
        );
        pkg.raw_assets
            .insert("Metadata/Properties.plist".to_string(), b"plist".to_vec());
        pkg.raw_assets.insert(
            "QuickLook/Thumbnail.jpg".to_string(),
            vec![0xFF, 0xD8, 0xFF, 0xD9],
        );
        let nested_bytes = pkg.to_zip_bytes().unwrap();
        assert_eq!(
            classify_container_bytes(&nested_bytes).unwrap(),
            ContainerFormatKind::ModernIwaNestedZip
        );
        assert_eq!(
            extract_quicklook_thumbnail(&nested_bytes).unwrap(),
            Some(vec![0xFF, 0xD8, 0xFF, 0xD9])
        );
        let reopened = PagesPackage::from_zip_bytes(&nested_bytes).unwrap();
        assert_eq!(reopened.topology, ContainerTopology::NestedIndexZip);
        assert!(reopened.iwa_components.contains_key("Index/Document.iwa"));
    }

    #[test]
    fn rejects_duplicate_zip_entries_nul_paths_and_strips_bundle_prefix() {
        let dup = write_stored_zip(&[
            ("a.txt".to_string(), b"1".to_vec()),
            ("a.txt".to_string(), b"2".to_vec()),
        ])
        .unwrap();
        assert!(matches!(
            read_zip_entries(&dup),
            Err(ContainerError::ZipLimitExceeded(_))
        ));

        assert!(matches!(
            write_stored_zip(&[("bad\0name.txt".to_string(), b"x".to_vec())]),
            Err(ContainerError::UnsafeEntryPath(_))
        ));

        let dummy_obj = ArchiveObject::new_single(
            pgx2_wire::ObjectId(1),
            10_000,
            vec![1, 0, 5],
            pgx2_wire::RawMessage::default(),
        );
        let prefixed = write_stored_zip(&[
            (
                "Report.pages/Index/Document.iwa".to_string(),
                encode_iwa_objects(&[dummy_obj]),
            ),
            (
                "Report.pages/QuickLook/Thumbnail.jpg".to_string(),
                vec![0xFF, 0xD8, 0xFF, 0xD9],
            ),
        ])
        .unwrap();
        let pkg = PagesPackage::from_zip_bytes(&prefixed).unwrap();
        assert!(pkg.iwa_components.contains_key("Index/Document.iwa"));
        assert_eq!(
            extract_quicklook_thumbnail(&prefixed).unwrap(),
            Some(vec![0xFF, 0xD8, 0xFF, 0xD9])
        );

        let xml_plist =
            br#"<?xml version="1.0"?><plist><dict><key>isEncrypted</key><true/></dict></plist>"#;
        let plist_zip =
            write_stored_zip(&[("Metadata/Properties.plist".to_string(), xml_plist.to_vec())])
                .unwrap();
        assert_eq!(
            classify_container_bytes(&plist_zip).unwrap(),
            ContainerFormatKind::EncryptedIwpv2Zip
        );
    }

    #[test]
    fn skips_lzfse_collaboration_components_while_failing_closed_on_corrupt_rendering_iwa() {
        let valid_doc = encode_iwa_objects(&[ArchiveObject::new_single(
            pgx2_wire::ObjectId(1),
            10_000,
            vec![1, 0, 5],
            pgx2_wire::RawMessage::default(),
        )]);

        assert!(is_lzfse_magic(b"bvxn1234"));
        assert!(is_lzfse_magic(b"bvx-1234"));
        assert!(is_lzfse_magic(b"bvx$1234"));
        assert!(is_lzfse_magic(b"bvx21234"));
        assert!(!is_lzfse_magic(&valid_doc));
        assert!(is_non_rendering_collaboration_iwa(
            "Index/OperationStorage.iwa"
        ));
        assert!(is_non_rendering_collaboration_iwa(
            "Index/ActivityStream.iwa"
        ));
        assert!(is_non_rendering_collaboration_iwa(
            "Index/OperationStorage-42.iwa"
        ));
        assert!(!is_non_rendering_collaboration_iwa("Index/Document.iwa"));
        assert!(!is_non_rendering_collaboration_iwa("Index/Metadata.iwa"));

        let lzfse_ops = b"bvx2\x10\x00\x00\x00collab-ops-payload".to_vec();
        let lzfse_act = b"bvxn\x08\x00\x00\x00activity-stream".to_vec();
        let lzfse_dash = b"bvx-\x04\x00\x00\x00raw".to_vec();
        let lzfse_eos = b"bvx$".to_vec();

        let flat_zip = write_stored_zip(&[
            ("Index/Document.iwa".to_string(), valid_doc.clone()),
            ("Index/OperationStorage.iwa".to_string(), lzfse_ops.clone()),
            ("Index/ActivityStream.iwa".to_string(), lzfse_act.clone()),
            (
                "Index/OperationStorage-2.iwa".to_string(),
                lzfse_dash.clone(),
            ),
            ("Index/ActivityStream-2.iwa".to_string(), lzfse_eos.clone()),
        ])
        .unwrap();
        let mut flat_pkg = PagesPackage::from_zip_bytes(&flat_zip).unwrap();
        assert!(flat_pkg.iwa_components.contains_key("Index/Document.iwa"));
        assert!(!flat_pkg
            .iwa_components
            .contains_key("Index/OperationStorage.iwa"));
        assert!(!flat_pkg
            .iwa_components
            .contains_key("Index/ActivityStream.iwa"));
        assert_eq!(
            flat_pkg.raw_assets.get("Index/OperationStorage.iwa"),
            Some(&lzfse_ops)
        );
        assert_eq!(
            flat_pkg.raw_assets.get("Index/ActivityStream.iwa"),
            Some(&lzfse_act)
        );
        for slot in flat_pkg.iwa_components.values_mut() {
            assert!(!slot.ensure_decoded().unwrap().is_empty());
        }

        let roundtripped = flat_pkg.to_zip_bytes().unwrap();
        let reopened = PagesPackage::from_zip_bytes(&roundtripped).unwrap();
        assert_eq!(
            reopened.raw_assets.get("Index/OperationStorage.iwa"),
            Some(&lzfse_ops)
        );

        let inner_zip = write_stored_zip(&[
            ("Index/Document.iwa".to_string(), valid_doc.clone()),
            ("Index/OperationStorage.iwa".to_string(), lzfse_ops.clone()),
        ])
        .unwrap();
        let nested_zip = write_stored_zip(&[("Index.zip".to_string(), inner_zip)]).unwrap();
        let mut nested_pkg = PagesPackage::from_zip_bytes(&nested_zip).unwrap();
        assert!(!nested_pkg
            .iwa_components
            .contains_key("Index/OperationStorage.iwa"));
        assert_eq!(
            nested_pkg.raw_assets.get("Index/OperationStorage.iwa"),
            Some(&lzfse_ops)
        );
        for slot in nested_pkg.iwa_components.values_mut() {
            assert!(!slot.ensure_decoded().unwrap().is_empty());
        }
        let nested_rt = nested_pkg.to_zip_bytes().unwrap();
        let nested_reopened = PagesPackage::from_zip_bytes(&nested_rt).unwrap();
        assert_eq!(nested_reopened.topology, ContainerTopology::NestedIndexZip);
        assert_eq!(
            nested_reopened.raw_assets.get("Index/OperationStorage.iwa"),
            Some(&lzfse_ops)
        );

        let corrupt_doc_zip =
            write_stored_zip(&[("Index/Document.iwa".to_string(), lzfse_ops.clone())]).unwrap();
        let mut corrupt_pkg = PagesPackage::from_zip_bytes(&corrupt_doc_zip).unwrap();
        assert!(corrupt_pkg
            .iwa_components
            .contains_key("Index/Document.iwa"));
        let err = corrupt_pkg
            .iwa_components
            .get_mut("Index/Document.iwa")
            .unwrap()
            .ensure_decoded()
            .unwrap_err();
        assert!(matches!(err, ContainerError::Wire(_)));

        let corrupt_meta_zip = write_stored_zip(&[
            ("Index/Document.iwa".to_string(), valid_doc),
            ("Index/Metadata.iwa".to_string(), lzfse_ops),
        ])
        .unwrap();
        let mut corrupt_meta_pkg = PagesPackage::from_zip_bytes(&corrupt_meta_zip).unwrap();
        assert!(corrupt_meta_pkg
            .iwa_components
            .contains_key("Index/Metadata.iwa"));
        let meta_err = corrupt_meta_pkg
            .iwa_components
            .get_mut("Index/Metadata.iwa")
            .unwrap()
            .ensure_decoded()
            .unwrap_err();
        assert!(matches!(meta_err, ContainerError::Wire(_)));
    }
}
