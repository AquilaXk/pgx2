#![forbid(unsafe_code)]

//! Schema-free IWA Protobuf wire codec, ZigZag varints, `ColumnMask` projection, and `DirtyBitSet`.

/// Submodule `projector`.
pub mod projector;

pub use projector::{
    decode_projected_message, scan_archive_headers_only, ArchiveHeaderEntry, ColumnMask,
    DirtyBitSet, ProjectionStats,
};

use pgx2_snappy::{
    compress_iwa_chunks, decompress_iwa_chunks, SnappyError, DEFAULT_MAX_STREAM_BYTES,
};
use std::fmt;

/// Constant `MAX_WIRE_NESTING_DEPTH` (MAX WIRE NESTING DEPTH).
pub const MAX_WIRE_NESTING_DEPTH: usize = 32;
/// Constant `MAX_FIELDS_PER_MESSAGE` (MAX FIELDS PER MESSAGE).
pub const MAX_FIELDS_PER_MESSAGE: usize = 65_536;
/// Constant `MAX_ARCHIVE_RECORDS` (MAX ARCHIVE RECORDS).
pub const MAX_ARCHIVE_RECORDS: usize = 1_000_000;
/// Constant `MAX_DENSE_DIRTY_BITS` (MAX DENSE DIRTY BITS).
pub const MAX_DENSE_DIRTY_BITS: u64 = 1_048_576;

/// Represents `ObjectId` (object id) in `pgx2-wire`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ObjectId(pub u64);

/// Enumerates `WireType` variants for `pgx2-wire`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WireType {
    Varint,
    Fixed64,
    LengthDelimited,
    StartGroup,
    EndGroup,
    Fixed32,
}

/// Enumerates `WireError` variants for `pgx2-wire`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WireError {
    Snappy(SnappyError),
    UnexpectedEof,
    VarintOverflow,
    InvalidWireType(u8),
    ZeroFieldNumber,
    UnmatchedGroupEnd(u32),
    GroupDepthExceeded,
    SubmessageDepthExceeded,
    FieldCountExceeded,
    RecordCountExceeded,
    InvalidUtf8,
    MissingRequiredField(&'static str),
}

impl From<SnappyError> for WireError {
    fn from(e: SnappyError) -> Self {
        WireError::Snappy(e)
    }
}

impl fmt::Display for WireError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self)
    }
}

impl std::error::Error for WireError {}

/// Computes or performs `encode_zigzag_i64` in `pgx2-wire`.
#[inline]
pub fn encode_zigzag_i64(n: i64) -> u64 {
    ((n << 1) ^ (n >> 63)) as u64
}

/// Computes or performs `decode_zigzag_i64` in `pgx2-wire`.
#[inline]
pub fn decode_zigzag_i64(u: u64) -> i64 {
    ((u >> 1) as i64) ^ (-((u & 1) as i64))
}

/// Computes or performs `read_varint_u64` in `pgx2-wire`.
#[inline]
pub fn read_varint_u64(buf: &[u8], pos: &mut usize) -> Result<u64, WireError> {
    let rem = buf.len().saturating_sub(*pos);
    if rem >= 1 {
        let b0 = buf[*pos];
        if (b0 & 0x80) == 0 {
            *pos += 1;
            return Ok(b0 as u64);
        }
        if rem >= 2 {
            let b1 = buf[*pos + 1];
            if (b1 & 0x80) == 0 {
                *pos += 2;
                return Ok(((b0 & 0x7F) as u64) | ((b1 as u64) << 7));
            }
        }
    }
    let mut acc: u64 = 0;
    let mut shift: u32 = 0;
    for i in 0..10 {
        if *pos >= buf.len() {
            return Err(WireError::UnexpectedEof);
        }
        let b = buf[*pos];
        *pos += 1;
        if i == 9 && b > 1 {
            return Err(WireError::VarintOverflow);
        }
        acc |= ((b & 0x7F) as u64) << shift;
        if (b & 0x80) == 0 {
            return Ok(acc);
        }
        shift += 7;
    }
    Err(WireError::VarintOverflow)
}

/// Computes or performs `write_varint_u64` in `pgx2-wire`.
#[inline]
pub fn write_varint_u64(mut val: u64, out: &mut Vec<u8>) {
    while val >= 0x80 {
        out.push(((val as u8) & 0x7F) | 0x80);
        val >>= 7;
    }
    out.push(val as u8);
}

/// Enumerates `FieldValue` variants for `pgx2-wire`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldValue {
    Varint(u64),
    Fixed64([u8; 8]),
    LengthDelimited(Vec<u8>),
    Group(Vec<u8>),
    Fixed32([u8; 4]),
}

/// Represents `RawField` (raw field) in `pgx2-wire`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawField {
    pub field_number: u32,
    pub value: FieldValue,
    original_wire_bytes: Option<Vec<u8>>,
}

impl RawField {
    pub(crate) fn from_decoded_wire(
        field_number: u32,
        value: FieldValue,
        wire_bytes: Vec<u8>,
    ) -> Self {
        Self {
            field_number,
            value,
            original_wire_bytes: Some(wire_bytes),
        }
    }

    /// Executes `varint` on `RawField`.
    pub fn varint(field_number: u32, v: u64) -> Self {
        Self {
            field_number,
            value: FieldValue::Varint(v),
            original_wire_bytes: None,
        }
    }

    /// Executes `fixed32_f32` on `RawField`.
    pub fn fixed32_f32(field_number: u32, v: f32) -> Self {
        Self {
            field_number,
            value: FieldValue::Fixed32(v.to_le_bytes()),
            original_wire_bytes: None,
        }
    }

    /// Executes `fixed64_f64` on `RawField`.
    pub fn fixed64_f64(field_number: u32, v: f64) -> Self {
        Self {
            field_number,
            value: FieldValue::Fixed64(v.to_le_bytes()),
            original_wire_bytes: None,
        }
    }

    /// Executes `bytes` on `RawField`.
    pub fn bytes(field_number: u32, data: Vec<u8>) -> Self {
        Self {
            field_number,
            value: FieldValue::LengthDelimited(data),
            original_wire_bytes: None,
        }
    }

    /// Executes `encode` on `RawField`.
    pub fn encode(&self, out: &mut Vec<u8>) {
        if let Some(raw) = &self.original_wire_bytes {
            out.extend_from_slice(raw);
            return;
        }
        match &self.value {
            FieldValue::Varint(v) => {
                write_varint_u64((self.field_number as u64) << 3, out);
                write_varint_u64(*v, out);
            }
            FieldValue::Fixed64(b) => {
                write_varint_u64(((self.field_number as u64) << 3) | 1, out);
                out.extend_from_slice(b);
            }
            FieldValue::LengthDelimited(b) => {
                write_varint_u64(((self.field_number as u64) << 3) | 2, out);
                write_varint_u64(b.len() as u64, out);
                out.extend_from_slice(b);
            }
            FieldValue::Group(inner) => {
                write_varint_u64(((self.field_number as u64) << 3) | 3, out);
                out.extend_from_slice(inner);
                write_varint_u64(((self.field_number as u64) << 3) | 4, out);
            }
            FieldValue::Fixed32(b) => {
                write_varint_u64(((self.field_number as u64) << 3) | 5, out);
                out.extend_from_slice(b);
            }
        }
    }
}

pub(crate) fn skip_group(
    buf: &[u8],
    pos: &mut usize,
    expected_field: u32,
    depth: usize,
) -> Result<(), WireError> {
    if depth > MAX_WIRE_NESTING_DEPTH {
        return Err(WireError::GroupDepthExceeded);
    }
    let mut seen_fields = 0usize;
    loop {
        seen_fields = seen_fields
            .checked_add(1)
            .ok_or(WireError::FieldCountExceeded)?;
        if seen_fields > MAX_FIELDS_PER_MESSAGE {
            return Err(WireError::FieldCountExceeded);
        }
        let tag = read_varint_u64(buf, pos)?;
        let field_no = (tag >> 3) as u32;
        let wt = (tag & 0x07) as u8;
        if field_no == 0 {
            return Err(WireError::ZeroFieldNumber);
        }
        match wt {
            0 => {
                let _ = read_varint_u64(buf, pos)?;
            }
            1 => {
                let next = pos.checked_add(8).ok_or(WireError::UnexpectedEof)?;
                if next > buf.len() {
                    return Err(WireError::UnexpectedEof);
                }
                *pos = next;
            }
            2 => {
                let len = usize::try_from(read_varint_u64(buf, pos)?)
                    .map_err(|_| WireError::VarintOverflow)?;
                let next = pos.checked_add(len).ok_or(WireError::UnexpectedEof)?;
                if next > buf.len() {
                    return Err(WireError::UnexpectedEof);
                }
                *pos = next;
            }
            3 => skip_group(buf, pos, field_no, depth + 1)?,
            4 => {
                if field_no != expected_field {
                    return Err(WireError::UnmatchedGroupEnd(field_no));
                }
                return Ok(());
            }
            5 => {
                let next = pos.checked_add(4).ok_or(WireError::UnexpectedEof)?;
                if next > buf.len() {
                    return Err(WireError::UnexpectedEof);
                }
                *pos = next;
            }
            other => return Err(WireError::InvalidWireType(other)),
        }
    }
}

/// Computes or performs `validate_submessage_nesting` in `pgx2-wire`.
pub fn validate_submessage_nesting(buf: &[u8], max_depth: usize) -> Result<(), WireError> {
    fn walk(slice: &[u8], depth: usize, max_depth: usize) -> Result<(), WireError> {
        if depth > max_depth {
            return Err(WireError::SubmessageDepthExceeded);
        }
        let mut pos = 0usize;
        let mut count = 0usize;
        while pos < slice.len() {
            count = count.checked_add(1).ok_or(WireError::FieldCountExceeded)?;
            if count > MAX_FIELDS_PER_MESSAGE {
                return Err(WireError::FieldCountExceeded);
            }
            let tag = read_varint_u64(slice, &mut pos)?;
            let field_no = (tag >> 3) as u32;
            let wt = (tag & 0x07) as u8;
            if field_no == 0 {
                return Err(WireError::ZeroFieldNumber);
            }
            match wt {
                0 => {
                    let _ = read_varint_u64(slice, &mut pos)?;
                }
                1 => {
                    let next = pos.checked_add(8).ok_or(WireError::UnexpectedEof)?;
                    if next > slice.len() {
                        return Err(WireError::UnexpectedEof);
                    }
                    pos = next;
                }
                2 => {
                    let len = usize::try_from(read_varint_u64(slice, &mut pos)?)
                        .map_err(|_| WireError::VarintOverflow)?;
                    let next = pos.checked_add(len).ok_or(WireError::UnexpectedEof)?;
                    if next > slice.len() {
                        return Err(WireError::UnexpectedEof);
                    }
                    let sub = &slice[pos..next];
                    pos = next;
                    if !sub.is_empty() {
                        if let Err(
                            e
                            @ (WireError::SubmessageDepthExceeded | WireError::FieldCountExceeded),
                        ) = walk(sub, depth + 1, max_depth)
                        {
                            return Err(e);
                        }
                    }
                }
                3 => skip_group(slice, &mut pos, field_no, depth + 1)?,
                4 => return Err(WireError::UnmatchedGroupEnd(field_no)),
                5 => {
                    let next = pos.checked_add(4).ok_or(WireError::UnexpectedEof)?;
                    if next > slice.len() {
                        return Err(WireError::UnexpectedEof);
                    }
                    pos = next;
                }
                other => return Err(WireError::InvalidWireType(other)),
            }
        }
        Ok(())
    }
    walk(buf, 1, max_depth)
}

/// Represents `RawMessage` (raw message) in `pgx2-wire`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RawMessage {
    pub fields: Vec<RawField>,
}

impl RawMessage {
    /// Executes `decode` on `RawMessage`.
    pub fn decode(buf: &[u8]) -> Result<Self, WireError> {
        decode_projected_message(buf, ColumnMask::all()).map(|(msg, _)| msg)
    }

    /// Executes `decode_with_depth` on `RawMessage`.
    pub fn decode_with_depth(buf: &[u8], depth: usize) -> Result<Self, WireError> {
        if depth > MAX_WIRE_NESTING_DEPTH {
            return Err(WireError::SubmessageDepthExceeded);
        }
        Self::decode(buf)
    }

    /// Executes `encode` on `RawMessage`.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.fields.len().saturating_mul(8));
        for f in &self.fields {
            f.encode(&mut out);
        }
        out
    }

    /// Reads `RawMessage` via `get_varint`.
    pub fn get_varint(&self, field_number: u32) -> Option<u64> {
        self.fields.iter().rev().find_map(|f| {
            if f.field_number == field_number {
                if let FieldValue::Varint(v) = f.value {
                    return Some(v);
                }
            }
            None
        })
    }

    /// Reads `RawMessage` via `get_bool`.
    pub fn get_bool(&self, field_number: u32) -> Option<bool> {
        self.get_varint(field_number).map(|v| v != 0)
    }

    /// Reads `RawMessage` via `get_f32`.
    pub fn get_f32(&self, field_number: u32) -> Option<f32> {
        self.fields.iter().rev().find_map(|f| {
            if f.field_number == field_number {
                if let FieldValue::Fixed32(b) = f.value {
                    return Some(f32::from_le_bytes(b));
                }
            }
            None
        })
    }

    /// Reads `RawMessage` via `get_f64`.
    pub fn get_f64(&self, field_number: u32) -> Option<f64> {
        self.fields.iter().rev().find_map(|f| {
            if f.field_number == field_number {
                if let FieldValue::Fixed64(b) = f.value {
                    return Some(f64::from_le_bytes(b));
                }
            }
            None
        })
    }

    /// Reads `RawMessage` via `get_bytes`.
    pub fn get_bytes(&self, field_number: u32) -> Option<&[u8]> {
        self.fields.iter().rev().find_map(|f| {
            if f.field_number == field_number {
                if let FieldValue::LengthDelimited(b) = &f.value {
                    return Some(b.as_slice());
                }
            }
            None
        })
    }

    /// Reads `RawMessage` via `get_submessage`.
    pub fn get_submessage(
        &self,
        field_number: u32,
        depth: usize,
    ) -> Result<Option<RawMessage>, WireError> {
        if depth > MAX_WIRE_NESTING_DEPTH {
            return Err(WireError::SubmessageDepthExceeded);
        }
        match self.get_bytes(field_number) {
            Some(b) => RawMessage::decode_with_depth(b, depth + 1).map(Some),
            None => Ok(None),
        }
    }

    /// Reads `RawMessage` via `get_all_bytes`.
    pub fn get_all_bytes(&self, field_number: u32) -> Vec<&[u8]> {
        self.fields
            .iter()
            .filter_map(|f| {
                if f.field_number == field_number {
                    if let FieldValue::LengthDelimited(b) = &f.value {
                        return Some(b.as_slice());
                    }
                }
                None
            })
            .collect()
    }

    /// Reads `RawMessage` via `get_str`.
    pub fn get_str(&self, field_number: u32) -> Result<Option<&str>, WireError> {
        match self.get_bytes(field_number) {
            Some(b) => std::str::from_utf8(b)
                .map(Some)
                .map_err(|_| WireError::InvalidUtf8),
            None => Ok(None),
        }
    }

    /// Updates `RawMessage` via `set_varint`.
    pub fn set_varint(&mut self, field_number: u32, val: u64) {
        self.upsert_single(RawField::varint(field_number, val));
    }

    /// Updates `RawMessage` via `set_bool`.
    pub fn set_bool(&mut self, field_number: u32, val: bool) {
        self.set_varint(field_number, if val { 1 } else { 0 });
    }

    /// Updates `RawMessage` via `set_f32`.
    pub fn set_f32(&mut self, field_number: u32, val: f32) {
        self.upsert_single(RawField::fixed32_f32(field_number, val));
    }

    /// Updates `RawMessage` via `set_f64`.
    pub fn set_f64(&mut self, field_number: u32, val: f64) {
        self.upsert_single(RawField::fixed64_f64(field_number, val));
    }

    /// Updates `RawMessage` via `set_bytes`.
    pub fn set_bytes(&mut self, field_number: u32, data: Vec<u8>) {
        self.upsert_single(RawField::bytes(field_number, data));
    }

    /// Updates `RawMessage` via `set_str`.
    pub fn set_str(&mut self, field_number: u32, s: &str) {
        self.set_bytes(field_number, s.as_bytes().to_vec());
    }

    /// Executes `remove_field` on `RawMessage`.
    pub fn remove_field(&mut self, field_number: u32) {
        self.fields.retain(|f| f.field_number != field_number);
    }

    /// Executes `replace_repeated_bytes` on `RawMessage`.
    pub fn replace_repeated_bytes(&mut self, field_number: u32, items: Vec<Vec<u8>>) {
        let first_idx = self
            .fields
            .iter()
            .position(|f| f.field_number == field_number);
        self.fields.retain(|f| f.field_number != field_number);
        let insert_at = first_idx
            .unwrap_or(self.fields.len())
            .min(self.fields.len());
        for (offset, item) in items.into_iter().enumerate() {
            self.fields
                .insert(insert_at + offset, RawField::bytes(field_number, item));
        }
    }

    fn upsert_single(&mut self, replacement: RawField) {
        let target = replacement.field_number;
        if let Some(pos) = self.fields.iter().position(|f| f.field_number == target) {
            self.fields[pos] = replacement;
            let mut idx = pos + 1;
            while idx < self.fields.len() {
                if self.fields[idx].field_number == target {
                    self.fields.remove(idx);
                } else {
                    idx += 1;
                }
            }
        } else {
            self.fields.push(replacement);
        }
    }

    /// Executes `decode_packed_varints` on `RawMessage`.
    pub fn decode_packed_varints(&self, field_number: u32) -> Result<Vec<u64>, WireError> {
        let mut out = Vec::new();
        for f in &self.fields {
            if f.field_number == field_number {
                match &f.value {
                    FieldValue::LengthDelimited(buf) => {
                        let mut pos = 0;
                        while pos < buf.len() {
                            if out.len() >= MAX_ARCHIVE_RECORDS {
                                return Err(WireError::RecordCountExceeded);
                            }
                            out.push(read_varint_u64(buf, &mut pos)?);
                        }
                    }
                    FieldValue::Varint(v) => {
                        if out.len() >= MAX_ARCHIVE_RECORDS {
                            return Err(WireError::RecordCountExceeded);
                        }
                        out.push(*v);
                    }
                    _ => {}
                }
            }
        }
        Ok(out)
    }

    /// Updates `RawMessage` via `set_packed_varints`.
    pub fn set_packed_varints(&mut self, field_number: u32, values: &[u64]) {
        if values.is_empty() {
            self.fields.retain(|f| f.field_number != field_number);
            return;
        }
        let mut buf = Vec::with_capacity(values.len().saturating_mul(2));
        for &v in values {
            write_varint_u64(v, &mut buf);
        }
        self.set_bytes(field_number, buf);
    }
}

/// Computes or performs `encode_reference` in `pgx2-wire`.
pub fn encode_reference(id: ObjectId) -> Vec<u8> {
    let mut msg = RawMessage::default();
    msg.set_varint(1, id.0);
    msg.encode()
}

/// Computes or performs `decode_reference` in `pgx2-wire`.
pub fn decode_reference(bytes: &[u8]) -> Result<ObjectId, WireError> {
    let msg = RawMessage::decode(bytes)?;
    let id = msg
        .get_varint(1)
        .ok_or(WireError::MissingRequiredField("TSP.Reference.identifier"))?;
    Ok(ObjectId(id))
}

/// Represents `MessageInfo` (message info) in `pgx2-wire`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageInfo {
    pub message_type: u32,
    pub version: Vec<u32>,
    pub length: u32,
    pub object_references: Vec<ObjectId>,
    pub data_references: Vec<u64>,
    raw: RawMessage,
}

impl MessageInfo {
    /// Creates a new `MessageInfo` instance.
    pub fn new(message_type: u32, version: Vec<u32>, length: u32) -> Self {
        let mut raw = RawMessage::default();
        raw.set_varint(1, message_type as u64);
        let ver_u64: Vec<u64> = version.iter().map(|&v| v as u64).collect();
        raw.set_packed_varints(2, &ver_u64);
        raw.set_varint(3, length as u64);
        Self {
            message_type,
            version,
            length,
            object_references: Vec::new(),
            data_references: Vec::new(),
            raw,
        }
    }

    /// Executes `decode` on `MessageInfo`.
    pub fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        let raw = RawMessage::decode_with_depth(bytes, 1)?;
        let message_type =
            raw.get_varint(1)
                .ok_or(WireError::MissingRequiredField("MessageInfo.type"))? as u32;
        let version = raw
            .decode_packed_varints(2)?
            .into_iter()
            .map(|v| v as u32)
            .collect();
        let length_u64 = raw
            .get_varint(3)
            .ok_or(WireError::MissingRequiredField("MessageInfo.length"))?;
        let length = u32::try_from(length_u64).map_err(|_| WireError::VarintOverflow)?;
        let object_references = raw
            .decode_packed_varints(5)?
            .into_iter()
            .map(ObjectId)
            .collect();
        let data_references = raw.decode_packed_varints(6)?;
        Ok(Self {
            message_type,
            version,
            length,
            object_references,
            data_references,
            raw,
        })
    }

    /// Executes `sync_and_encode` on `MessageInfo`.
    pub fn sync_and_encode(&mut self) -> Vec<u8> {
        self.raw.set_varint(1, self.message_type as u64);
        let ver_u64: Vec<u64> = self.version.iter().map(|&v| v as u64).collect();
        self.raw.set_packed_varints(2, &ver_u64);
        self.raw.set_varint(3, self.length as u64);
        let obj_u64: Vec<u64> = self.object_references.iter().map(|o| o.0).collect();
        self.raw.set_packed_varints(5, &obj_u64);
        self.raw.set_packed_varints(6, &self.data_references);
        self.raw.encode()
    }
}

/// Represents `ArchiveObject` (archive object) in `pgx2-wire`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveObject {
    pub id: ObjectId,
    pub messages: Vec<(MessageInfo, RawMessage)>,
    untouched_frame: Option<Vec<u8>>,
    raw_archive_info: RawMessage,
}

impl ArchiveObject {
    /// Executes `new_single` on `ArchiveObject`.
    pub fn new_single(
        id: ObjectId,
        message_type: u32,
        version: Vec<u32>,
        payload: RawMessage,
    ) -> Self {
        let encoded_len = payload.encode().len() as u32;
        let info = MessageInfo::new(message_type, version, encoded_len);
        let mut raw_archive_info = RawMessage::default();
        raw_archive_info.set_varint(1, id.0);
        Self {
            id,
            messages: vec![(info, payload)],
            untouched_frame: None,
            raw_archive_info,
        }
    }

    /// Executes `primary_type` on `ArchiveObject`.
    pub fn primary_type(&self) -> Option<u32> {
        self.messages.first().map(|(m, _)| m.message_type)
    }

    /// Executes `primary_message` on `ArchiveObject`.
    pub fn primary_message(&self) -> Option<&RawMessage> {
        self.messages.first().map(|(_, p)| p)
    }

    /// Executes `primary_message_mut` on `ArchiveObject`.
    pub fn primary_message_mut(&mut self) -> Option<&mut RawMessage> {
        self.untouched_frame = None;
        self.messages.first_mut().map(|(_, p)| p)
    }

    /// Updates `ArchiveObject` via `set_object_references`.
    pub fn set_object_references(&mut self, refs: Vec<ObjectId>) {
        self.untouched_frame = None;
        if let Some((info, _)) = self.messages.first_mut() {
            info.object_references = refs;
        }
    }

    /// Updates `ArchiveObject` via `set_data_references`.
    pub fn set_data_references(&mut self, refs: Vec<u64>) {
        self.untouched_frame = None;
        if let Some((info, _)) = self.messages.first_mut() {
            info.data_references = refs;
        }
    }

    /// Executes `encode_frame` on `ArchiveObject`.
    pub fn encode_frame(&self) -> Vec<u8> {
        if let Some(verbatim) = &self.untouched_frame {
            return verbatim.clone();
        }
        let mut payloads_encoded = Vec::with_capacity(self.messages.len());
        let mut msg_info_bytes = Vec::with_capacity(self.messages.len());
        for (info, msg) in &self.messages {
            let p_bytes = msg.encode();
            let mut cloned_info = info.clone();
            cloned_info.length = p_bytes.len() as u32;
            msg_info_bytes.push(cloned_info.sync_and_encode());
            payloads_encoded.push(p_bytes);
        }

        let mut ai = self.raw_archive_info.clone();
        ai.set_varint(1, self.id.0);
        ai.replace_repeated_bytes(2, msg_info_bytes);
        let ai_bytes = ai.encode();

        let mut frame = Vec::with_capacity(ai_bytes.len() + 16);
        write_varint_u64(ai_bytes.len() as u64, &mut frame);
        frame.extend_from_slice(&ai_bytes);
        for p in payloads_encoded {
            frame.extend_from_slice(&p);
        }
        frame
    }
}

/// Computes or performs `decode_iwa_objects` in `pgx2-wire`.
pub fn decode_iwa_objects(iwa_compressed: &[u8]) -> Result<Vec<ArchiveObject>, WireError> {
    decode_iwa_objects_with_limit(iwa_compressed, DEFAULT_MAX_STREAM_BYTES)
}

/// Computes or performs `decode_iwa_objects_with_limit` in `pgx2-wire`.
pub fn decode_iwa_objects_with_limit(
    iwa_compressed: &[u8],
    max_stream_bytes: usize,
) -> Result<Vec<ArchiveObject>, WireError> {
    let stream = decompress_iwa_chunks(iwa_compressed, max_stream_bytes)?;
    decode_uncompressed_archive_stream(&stream)
}

/// Computes or performs `decode_uncompressed_archive_stream` in `pgx2-wire`.
pub fn decode_uncompressed_archive_stream(stream: &[u8]) -> Result<Vec<ArchiveObject>, WireError> {
    let mut pos = 0usize;
    let mut objects = Vec::new();
    let mut total_records = 0usize;

    while pos < stream.len() {
        total_records = total_records
            .checked_add(1)
            .ok_or(WireError::RecordCountExceeded)?;
        if total_records > MAX_ARCHIVE_RECORDS {
            return Err(WireError::RecordCountExceeded);
        }

        let frame_start = pos;
        let ai_len = usize::try_from(read_varint_u64(stream, &mut pos)?)
            .map_err(|_| WireError::VarintOverflow)?;
        let ai_end = pos.checked_add(ai_len).ok_or(WireError::UnexpectedEof)?;
        if ai_end > stream.len() {
            return Err(WireError::UnexpectedEof);
        }
        let raw_ai = RawMessage::decode_with_depth(&stream[pos..ai_end], 1)?;
        pos = ai_end;

        let id = ObjectId(
            raw_ai
                .get_varint(1)
                .ok_or(WireError::MissingRequiredField("ArchiveInfo.identifier"))?,
        );
        let mi_list = raw_ai.get_all_bytes(2);
        if mi_list.len() > MAX_FIELDS_PER_MESSAGE {
            return Err(WireError::FieldCountExceeded);
        }
        let mut messages = Vec::with_capacity(mi_list.len());
        for mi_bytes in mi_list {
            let mi = MessageInfo::decode(mi_bytes)?;
            let payload_len = mi.length as usize;
            let payload_end = pos
                .checked_add(payload_len)
                .ok_or(WireError::UnexpectedEof)?;
            if payload_end > stream.len() {
                return Err(WireError::UnexpectedEof);
            }
            let payload = RawMessage::decode_with_depth(&stream[pos..payload_end], 1)?;
            pos = payload_end;
            messages.push((mi, payload));
        }

        objects.push(ArchiveObject {
            id,
            messages,
            untouched_frame: Some(stream[frame_start..pos].to_vec()),
            raw_archive_info: raw_ai,
        });
    }

    Ok(objects)
}

/// Computes or performs `encode_iwa_objects` in `pgx2-wire`.
pub fn encode_iwa_objects(objects: &[ArchiveObject]) -> Vec<u8> {
    let mut stream = Vec::new();
    for obj in objects {
        stream.extend_from_slice(&obj.encode_frame());
    }
    compress_iwa_chunks(&stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_vector_d_e_and_columnar_projector_skip() {
        let vector_d: [u8; 26] = [
            0x00, 0x16, 0x00, 0x00, 0x14, 0x4c, 0x0e, 0x08, 0x01, 0x12, 0x0a, 0x08, 0x90, 0x4e,
            0x12, 0x03, 0x01, 0x00, 0x05, 0x18, 0x05, 0x08, 0x2a, 0x98, 0x06, 0x01,
        ];

        let uncomp = decompress_iwa_chunks(&vector_d, 1024).unwrap();
        let headers = scan_archive_headers_only(&uncomp).unwrap();
        assert_eq!(headers.len(), 1);
        assert_eq!(headers[0].id, ObjectId(1));
        assert_eq!(headers[0].primary_type, 10_000);
        assert_eq!(headers[0].payload_len, 5);

        let mut big = RawMessage::default();
        big.set_varint(1, 77);
        big.set_bytes(3, vec![0x41; 4096]);
        big.set_f64(7, 42.5);
        let wire = big.encode();

        let (proj, stats) =
            decode_projected_message(&wire, ColumnMask::from_fields(&[1, 7])).unwrap();
        assert_eq!(proj.get_varint(1), Some(77));
        assert_eq!(proj.get_f64(7), Some(42.5));
        assert!(proj.get_bytes(3).is_none());
        assert_eq!(stats.matched_fields, 2);
        assert_eq!(stats.skipped_fields, 1);
        assert!(stats.skipped_bytes >= 4096);
    }

    #[test]
    fn dirty_bitset_tzcnt_iteration_sparse_oom_guard_and_zigzag() {
        let mut bs = DirtyBitSet::with_capacity_bits(256);
        for &id in &[3u64, 64, 127, 513, 1_732_614, u64::MAX - 1] {
            bs.insert(id);
        }
        assert_eq!(bs.count_ones(), 6);
        assert!(bs.contains(127));
        assert!(bs.contains(1_732_614));
        assert!(bs.contains(u64::MAX - 1));
        assert!(!bs.contains(128));
        let collected: Vec<u64> = bs.iter_ones().collect();
        assert_eq!(collected, vec![3, 64, 127, 513, 1_732_614, u64::MAX - 1]);

        for &v in &[0i64, -1, 1, -2, i64::MIN + 1, i64::MAX] {
            assert_eq!(decode_zigzag_i64(encode_zigzag_i64(v)), v);
        }
    }

    #[test]
    fn rejects_excessive_submessage_nesting_and_overflow_len() {
        let mut nested = vec![0x08, 0x01];
        for _ in 0..40 {
            let mut m = RawMessage::default();
            m.set_bytes(1, nested);
            nested = m.encode();
        }
        assert_eq!(
            validate_submessage_nesting(&nested, MAX_WIRE_NESTING_DEPTH),
            Err(WireError::SubmessageDepthExceeded)
        );
    }
}
