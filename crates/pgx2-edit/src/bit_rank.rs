#![forbid(unsafe_code)]

use crate::{EditError, Utf16Offset, Utf8Offset};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RankBlock {
    prefix_utf16: u32,
    prefix_chars: u32,
    lead_mask: u64,
    surrogate_mask: u64,
}

/// Represents `BitRankUtfIndex` (bit rank utf index) in `bit_rank`.
#[derive(Debug, Clone)]
pub struct BitRankUtfIndex {
    blocks: Vec<RankBlock>,
    text_byte_len: usize,
    total_utf16: u32,
    total_chars: u32,
}

impl BitRankUtfIndex {
    /// Executes `build` on `BitRankUtfIndex`.
    pub fn build(text: &str) -> Self {
        let bytes = text.as_bytes();
        let num_blocks = (bytes.len() + 63) >> 6;
        let mut blocks = Vec::with_capacity(num_blocks.max(1));
        let mut acc_u16 = 0u32;
        let mut acc_chars = 0u32;

        for chunk in bytes.chunks(64) {
            let mut lead_mask = 0u64;
            let mut surrogate_mask = 0u64;
            for (i, &b) in chunk.iter().enumerate() {
                if (b & 0xC0) != 0x80 {
                    lead_mask |= 1u64 << i;
                }
                if (b & 0xF8) == 0xF0 {
                    surrogate_mask |= 1u64 << i;
                }
            }
            let leads = lead_mask.count_ones();
            let surs = surrogate_mask.count_ones();
            blocks.push(RankBlock {
                prefix_utf16: acc_u16,
                prefix_chars: acc_chars,
                lead_mask,
                surrogate_mask,
            });
            acc_u16 += leads + surs;
            acc_chars += leads;
        }

        if blocks.is_empty() {
            blocks.push(RankBlock {
                prefix_utf16: 0,
                prefix_chars: 0,
                lead_mask: 0,
                surrogate_mask: 0,
            });
        }

        Self {
            blocks,
            text_byte_len: bytes.len(),
            total_utf16: acc_u16,
            total_chars: acc_chars,
        }
    }

    /// Executes `heap_bytes` on `BitRankUtfIndex`.
    #[inline]
    pub fn heap_bytes(&self) -> usize {
        self.blocks.capacity() * std::mem::size_of::<RankBlock>()
    }

    /// Executes `total_utf16` on `BitRankUtfIndex`.
    #[inline]
    pub fn total_utf16(&self) -> Utf16Offset {
        Utf16Offset(self.total_utf16)
    }

    /// Executes `total_chars` on `BitRankUtfIndex`.
    #[inline]
    pub fn total_chars(&self) -> u32 {
        self.total_chars
    }

    /// Converts `BitRankUtfIndex` using `to_utf16`.
    #[inline]
    pub fn to_utf16(&self, offset: Utf8Offset) -> Result<Utf16Offset, EditError> {
        let b_off = offset.0;
        if b_off == self.text_byte_len {
            return Ok(Utf16Offset(self.total_utf16));
        }
        if b_off > self.text_byte_len {
            return Err(EditError::InvalidUtf8Boundary(b_off));
        }
        let blk = &self.blocks[b_off >> 6];
        let bit = b_off & 63;
        if ((blk.lead_mask >> bit) & 1) == 0 {
            return Err(EditError::InvalidUtf8Boundary(b_off));
        }
        let before_mask = if bit == 0 { 0 } else { (1u64 << bit) - 1 };
        let u16_pos = blk.prefix_utf16
            + (blk.lead_mask & before_mask).count_ones()
            + (blk.surrogate_mask & before_mask).count_ones();
        Ok(Utf16Offset(u16_pos))
    }

    /// Converts `BitRankUtfIndex` using `to_utf8`.
    pub fn to_utf8(&self, offset: Utf16Offset) -> Result<Utf8Offset, EditError> {
        let target = offset.0;
        if target == self.total_utf16 {
            return Ok(Utf8Offset(self.text_byte_len));
        }
        if target > self.total_utf16 {
            return Err(EditError::InvalidUtf16Boundary(target));
        }

        let blk_idx = match self
            .blocks
            .binary_search_by(|b| b.prefix_utf16.cmp(&target))
        {
            Ok(mut i) => {
                while i + 1 < self.blocks.len() && self.blocks[i + 1].prefix_utf16 == target {
                    i += 1;
                }
                i
            }
            Err(ins) => ins.saturating_sub(1),
        };

        let blk = &self.blocks[blk_idx];
        let mut cur_u16 = blk.prefix_utf16;
        let mut leads = blk.lead_mask;
        let surs = blk.surrogate_mask;

        while leads != 0 {
            let bit = leads.trailing_zeros() as usize;
            if cur_u16 == target {
                return Ok(Utf8Offset((blk_idx << 6) + bit));
            }
            let step = 1u32 + (((surs >> bit) & 1) as u32);
            if cur_u16 + step > target {
                return Err(EditError::InvalidUtf16Boundary(target));
            }
            cur_u16 += step;
            leads &= leads - 1;
        }

        Err(EditError::InvalidUtf16Boundary(target))
    }

    /// Executes `snap_utf16_floor` on `BitRankUtfIndex`.
    pub fn snap_utf16_floor(&self, raw_utf16: u32) -> Utf16Offset {
        let clamped = raw_utf16.min(self.total_utf16);
        if self.to_utf8(Utf16Offset(clamped)).is_ok() {
            Utf16Offset(clamped)
        } else {
            Utf16Offset(clamped.saturating_sub(1))
        }
    }
}
