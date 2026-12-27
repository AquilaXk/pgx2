#![forbid(unsafe_code)]

//! Shared wire error, 128-bit UUID, color decoding, and `SecurityBudget` helpers for native `TST`/`TSCE` binary decoders.

use crate::merge_border::MergeConflictError;
use pgx2_contracts::{BudgetViolation, SecurityBudget};
use pgx2_wire::{RawMessage, WireError};
use std::fmt;

/// 128-bit reference-app archive UUID (`TSP.UUID` `{ lower, upper }`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Uuid128 {
    /// Low 64 bits (`TSP.UUID.lower`).
    pub lower: u64,
    /// High 64 bits (`TSP.UUID.upper`).
    pub upper: u64,
}

impl Uuid128 {
    /// Creates a `Uuid128` from `(upper, lower)` halves.
    pub const fn new(upper: u64, lower: u64) -> Self {
        Self { lower, upper }
    }

    /// Returns `true` when both halves are zero.
    pub const fn is_zero(self) -> bool {
        self.lower == 0 && self.upper == 0
    }

    /// Encodes into a `TSP.UUID` protobuf message (`f1 = lower`, `f2 = upper`).
    pub fn encode_tsp_uuid(self) -> Vec<u8> {
        let mut msg = RawMessage::default();
        msg.set_varint(1, self.lower);
        msg.set_varint(2, self.upper);
        msg.encode()
    }

    /// Decodes a `TSP.UUID` protobuf message or raw 16-byte little-endian UUID.
    pub fn decode_tsp_uuid(bytes: &[u8]) -> Result<Self, NativeTableWireError> {
        if bytes.len() == 16 {
            if let Ok(msg) = RawMessage::decode(bytes) {
                if let (Some(lo), Some(hi)) = (msg.get_varint(1), msg.get_varint(2)) {
                    return Ok(Self {
                        lower: lo,
                        upper: hi,
                    });
                }
            }
            let mut lo_b = [0u8; 8];
            let mut hi_b = [0u8; 8];
            lo_b.copy_from_slice(&bytes[0..8]);
            hi_b.copy_from_slice(&bytes[8..16]);
            return Ok(Self {
                lower: u64::from_le_bytes(lo_b),
                upper: u64::from_le_bytes(hi_b),
            });
        }
        let msg = RawMessage::decode(bytes)?;
        let lower = msg.get_varint(1).unwrap_or(0);
        let upper = msg.get_varint(2).unwrap_or(0);
        if lower == 0 && upper == 0 && !bytes.is_empty() {
            return Err(NativeTableWireError::MalformedPayload("TSP.UUID"));
        }
        Ok(Self { lower, upper })
    }
}

/// Fail-closed error type returned by native `TST` / `TSCE` / `TSK` binary decoders.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NativeTableWireError {
    /// A `SecurityBudget` limit was violated.
    Budget(BudgetViolation),
    /// Underlying protobuf TLV wire decoding failed.
    Wire(WireError),
    /// Decoded merge regions violated sheet bounds or overlapped.
    MergeConflict(MergeConflictError),
    /// Structural or semantic violation inside a table wire message.
    MalformedPayload(&'static str),
    /// Encountered an unrecognized `TSCE` AST node opcode.
    UnsupportedAstToken(u32),
    /// RPN formula evaluation stack underflowed while decompiling an AST.
    FormulaStackUnderflow,
    /// Formula AST depth exceeded `SecurityBudget::max_formula_ast_depth`.
    FormulaDepthExceeded {
        /// Observed stack or nesting depth.
        depth: usize,
        /// Configured budget limit.
        limit: usize,
    },
    /// Referenced row or column UUID could not be found in the `6267` UID map.
    UnresolvedUid {
        /// High 64 bits of the missing UUID.
        upper: u64,
        /// Low 64 bits of the missing UUID.
        lower: u64,
    },
}

impl From<BudgetViolation> for NativeTableWireError {
    fn from(v: BudgetViolation) -> Self {
        Self::Budget(v)
    }
}

impl From<WireError> for NativeTableWireError {
    fn from(e: WireError) -> Self {
        Self::Wire(e)
    }
}

impl From<MergeConflictError> for NativeTableWireError {
    fn from(e: MergeConflictError) -> Self {
        Self::MergeConflict(e)
    }
}

impl fmt::Display for NativeTableWireError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Budget(v) => write!(f, "native table wire budget violation: {}", v),
            Self::Wire(e) => write!(f, "native table wire decode error: {}", e),
            Self::MergeConflict(e) => write!(f, "native table merge conflict: {}", e),
            Self::MalformedPayload(ctx) => write!(f, "malformed native table payload '{}'", ctx),
            Self::UnsupportedAstToken(op) => write!(f, "unsupported TSCE AST token {}", op),
            Self::FormulaStackUnderflow => {
                write!(f, "TSCE formula RPN stack underflow during decompilation")
            }
            Self::FormulaDepthExceeded { depth, limit } => {
                write!(f, "TSCE formula depth {} exceeds limit {}", depth, limit)
            }
            Self::UnresolvedUid { upper, lower } => {
                write!(f, "unresolved table axis UUID {:016x}{:016x}", upper, lower)
            }
        }
    }
}

impl std::error::Error for NativeTableWireError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Budget(v) => Some(v),
            Self::Wire(e) => Some(e),
            Self::MergeConflict(e) => Some(e),
            _ => None,
        }
    }
}

/// Validates input byte length against `SecurityBudget` and decodes a `RawMessage`.
pub fn decode_wire_msg_bounded(
    bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<RawMessage, NativeTableWireError> {
    budget.validate()?;
    budget.check_entry_bytes(bytes.len())?;
    RawMessage::decode(bytes).map_err(NativeTableWireError::from)
}

/// Decodes a `TSP.Color` protobuf message into packed `0xRRGGBBAA`.
pub fn decode_tsp_color_rgba(bytes: &[u8]) -> Option<u32> {
    let msg = RawMessage::decode(bytes).ok()?;
    let conv = |f: f32| (f.clamp(0.0, 1.0) * 255.0).round() as u32;
    let model = msg.get_varint(1).unwrap_or(1);
    let a = conv(msg.get_f32(6).unwrap_or(1.0));
    if model == 3 {
        let w = conv(msg.get_f32(12).or_else(|| msg.get_f32(3)).unwrap_or(0.0));
        return Some((w << 24) | (w << 16) | (w << 8) | a);
    }
    if model == 2 {
        let c = msg.get_f32(7).unwrap_or(0.0).clamp(0.0, 1.0);
        let m = msg.get_f32(8).unwrap_or(0.0).clamp(0.0, 1.0);
        let y = msg.get_f32(9).unwrap_or(0.0).clamp(0.0, 1.0);
        let k = msg.get_f32(10).unwrap_or(0.0).clamp(0.0, 1.0);
        let r = conv((1.0 - c) * (1.0 - k));
        let g = conv((1.0 - m) * (1.0 - k));
        let b = conv((1.0 - y) * (1.0 - k));
        return Some((r << 24) | (g << 16) | (b << 8) | a);
    }
    if msg.get_f32(3).is_some()
        || msg.get_f32(4).is_some()
        || msg.get_f32(5).is_some()
        || msg.get_f32(6).is_some()
    {
        let r = conv(msg.get_f32(3).unwrap_or(0.0));
        let g = conv(msg.get_f32(4).unwrap_or(0.0));
        let b = conv(msg.get_f32(5).unwrap_or(0.0));
        return Some((r << 24) | (g << 16) | (b << 8) | a);
    }
    msg.get_varint(2).map(|v| v as u32)
}

/// Converts a zero-based column index into A1 column letters (`0 -> "A"`, `26 -> "AA"`).
pub fn col_index_to_letters(mut col: u32) -> String {
    let mut chars = Vec::with_capacity(4);
    loop {
        chars.push((b'A' + ((col % 26) as u8)) as char);
        if col < 26 {
            break;
        }
        col = col / 26 - 1;
    }
    chars.into_iter().rev().collect()
}
