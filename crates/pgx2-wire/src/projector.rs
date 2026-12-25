#![forbid(unsafe_code)]

use crate::{
    read_varint_u64, skip_group, FieldValue, ObjectId, RawField, RawMessage, WireError,
    MAX_ARCHIVE_RECORDS, MAX_DENSE_DIRTY_BITS, MAX_FIELDS_PER_MESSAGE,
};
use std::collections::BTreeSet;

/// Represents `DirtyBitSet` (dirty bit set) in `projector`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DirtyBitSet {
    words: Vec<u64>,
    overflow_sparse: BTreeSet<u64>,
}

impl DirtyBitSet {
    /// Executes `with_capacity_bits` on `DirtyBitSet`.
    pub fn with_capacity_bits(bits: usize) -> Self {
        let capped = bits.min(MAX_DENSE_DIRTY_BITS as usize);
        Self {
            words: vec![0u64; (capped + 63) >> 6],
            overflow_sparse: BTreeSet::new(),
        }
    }

    /// Executes `insert` on `DirtyBitSet`.
    #[inline]
    pub fn insert(&mut self, id: u64) {
        if id >= MAX_DENSE_DIRTY_BITS {
            self.overflow_sparse.insert(id);
            return;
        }
        let idx = (id >> 6) as usize;
        if idx >= self.words.len() {
            self.words.resize(idx + 1, 0);
        }
        self.words[idx] |= 1u64 << (id & 63);
    }

    /// Executes `remove` on `DirtyBitSet`.
    #[inline]
    pub fn remove(&mut self, id: u64) {
        if id >= MAX_DENSE_DIRTY_BITS {
            self.overflow_sparse.remove(&id);
            return;
        }
        let idx = (id >> 6) as usize;
        if idx < self.words.len() {
            self.words[idx] &= !(1u64 << (id & 63));
        }
    }

    /// Executes `contains` on `DirtyBitSet`.
    #[inline]
    pub fn contains(&self, id: u64) -> bool {
        if id >= MAX_DENSE_DIRTY_BITS {
            return self.overflow_sparse.contains(&id);
        }
        let idx = (id >> 6) as usize;
        match self.words.get(idx) {
            Some(&w) => ((w >> (id & 63)) & 1) != 0,
            None => false,
        }
    }

    /// Executes `count_ones` on `DirtyBitSet`.
    #[inline]
    pub fn count_ones(&self) -> usize {
        let dense: usize = self.words.iter().map(|w| w.count_ones() as usize).sum();
        dense.saturating_add(self.overflow_sparse.len())
    }

    /// Executes `clear` on `DirtyBitSet`.
    #[inline]
    pub fn clear(&mut self) {
        self.words.fill(0);
        self.overflow_sparse.clear();
    }

    /// Executes `union_with` on `DirtyBitSet`.
    pub fn union_with(&mut self, other: &Self) {
        if other.words.len() > self.words.len() {
            self.words.resize(other.words.len(), 0);
        }
        for (dst, &src) in self.words.iter_mut().zip(other.words.iter()) {
            *dst |= src;
        }
        for &hi in &other.overflow_sparse {
            self.overflow_sparse.insert(hi);
        }
    }

    /// Executes `iter_ones` on `DirtyBitSet`.
    pub fn iter_ones(&self) -> DirtyBitIter<'_> {
        let first_word = self.words.first().copied().unwrap_or(0);
        DirtyBitIter {
            words: &self.words,
            word_idx: 0,
            current_word: first_word,
            sparse_iter: self.overflow_sparse.iter(),
        }
    }
}

/// Represents `DirtyBitIter` (dirty bit iter) in `projector`.
pub struct DirtyBitIter<'a> {
    words: &'a [u64],
    word_idx: usize,
    current_word: u64,
    sparse_iter: std::collections::btree_set::Iter<'a, u64>,
}

impl<'a> Iterator for DirtyBitIter<'a> {
    type Item = u64;

    fn next(&mut self) -> Option<u64> {
        while self.word_idx < self.words.len() {
            if self.current_word != 0 {
                let tz = self.current_word.trailing_zeros() as u64;
                self.current_word &= self.current_word - 1;
                return Some(((self.word_idx as u64) << 6) | tz);
            }
            self.word_idx += 1;
            if self.word_idx < self.words.len() {
                self.current_word = self.words[self.word_idx];
            }
        }
        self.sparse_iter.next().copied()
    }
}

/// Represents `ColumnMask` (column mask) in `projector`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColumnMask {
    low_128: u128,
    include_high_fields: bool,
}

impl ColumnMask {
    /// Executes `empty` on `ColumnMask`.
    pub const fn empty() -> Self {
        Self {
            low_128: 0,
            include_high_fields: false,
        }
    }

    /// Executes `all` on `ColumnMask`.
    pub const fn all() -> Self {
        Self {
            low_128: u128::MAX,
            include_high_fields: true,
        }
    }

    /// Constructs `ColumnMask` via `from_fields`.
    pub fn from_fields(fields: &[u32]) -> Self {
        let mut mask = Self::empty();
        for &f in fields {
            mask = mask.with_field(f);
        }
        mask
    }

    /// Executes `with_field` on `ColumnMask`.
    #[inline]
    pub const fn with_field(mut self, field_no: u32) -> Self {
        if field_no < 128 {
            self.low_128 |= 1u128 << field_no;
        } else {
            self.include_high_fields = true;
        }
        self
    }

    /// Executes `matches` on `ColumnMask`.
    #[inline]
    pub const fn matches(&self, field_no: u32) -> bool {
        if field_no < 128 {
            ((self.low_128 >> field_no) & 1) != 0
        } else {
            self.include_high_fields
        }
    }
}

/// Represents `ProjectionStats` (projection stats) in `projector`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProjectionStats {
    pub matched_fields: usize,
    pub skipped_fields: usize,
    pub skipped_bytes: usize,
}

/// Computes or performs `decode_projected_message` in `projector`.
pub fn decode_projected_message(
    buf: &[u8],
    mask: ColumnMask,
) -> Result<(RawMessage, ProjectionStats), WireError> {
    let mut pos = 0usize;
    let mut fields = Vec::new();
    let mut stats = ProjectionStats::default();
    let mut total_seen_fields = 0usize;

    while pos < buf.len() {
        total_seen_fields = total_seen_fields
            .checked_add(1)
            .ok_or(WireError::FieldCountExceeded)?;
        if total_seen_fields > MAX_FIELDS_PER_MESSAGE {
            return Err(WireError::FieldCountExceeded);
        }

        let start = pos;
        let tag = read_varint_u64(buf, &mut pos)?;
        let field_number = (tag >> 3) as u32;
        let wt = (tag & 0x07) as u8;
        if field_number == 0 {
            return Err(WireError::ZeroFieldNumber);
        }

        if !mask.matches(field_number) {
            match wt {
                0 => {
                    let _ = read_varint_u64(buf, &mut pos)?;
                }
                1 => {
                    let next = pos.checked_add(8).ok_or(WireError::UnexpectedEof)?;
                    if next > buf.len() {
                        return Err(WireError::UnexpectedEof);
                    }
                    pos = next;
                }
                2 => {
                    let len = usize::try_from(read_varint_u64(buf, &mut pos)?)
                        .map_err(|_| WireError::VarintOverflow)?;
                    let next = pos.checked_add(len).ok_or(WireError::UnexpectedEof)?;
                    if next > buf.len() {
                        return Err(WireError::UnexpectedEof);
                    }
                    pos = next;
                }
                3 => skip_group(buf, &mut pos, field_number, 1)?,
                4 => return Err(WireError::UnmatchedGroupEnd(field_number)),
                5 => {
                    let next = pos.checked_add(4).ok_or(WireError::UnexpectedEof)?;
                    if next > buf.len() {
                        return Err(WireError::UnexpectedEof);
                    }
                    pos = next;
                }
                other => return Err(WireError::InvalidWireType(other)),
            }
            stats.skipped_fields += 1;
            stats.skipped_bytes += pos - start;
            continue;
        }

        let value = match wt {
            0 => FieldValue::Varint(read_varint_u64(buf, &mut pos)?),
            1 => {
                let next = pos.checked_add(8).ok_or(WireError::UnexpectedEof)?;
                if next > buf.len() {
                    return Err(WireError::UnexpectedEof);
                }
                let mut arr = [0u8; 8];
                arr.copy_from_slice(&buf[pos..next]);
                pos = next;
                FieldValue::Fixed64(arr)
            }
            2 => {
                let len = usize::try_from(read_varint_u64(buf, &mut pos)?)
                    .map_err(|_| WireError::VarintOverflow)?;
                let next = pos.checked_add(len).ok_or(WireError::UnexpectedEof)?;
                if next > buf.len() {
                    return Err(WireError::UnexpectedEof);
                }
                let slice = buf[pos..next].to_vec();
                pos = next;
                FieldValue::LengthDelimited(slice)
            }
            3 => {
                let inner_start = pos;
                skip_group(buf, &mut pos, field_number, 1)?;
                FieldValue::Group(buf[inner_start..pos].to_vec())
            }
            4 => return Err(WireError::UnmatchedGroupEnd(field_number)),
            5 => {
                let next = pos.checked_add(4).ok_or(WireError::UnexpectedEof)?;
                if next > buf.len() {
                    return Err(WireError::UnexpectedEof);
                }
                let mut arr = [0u8; 4];
                arr.copy_from_slice(&buf[pos..next]);
                pos = next;
                FieldValue::Fixed32(arr)
            }
            other => return Err(WireError::InvalidWireType(other)),
        };
        stats.matched_fields += 1;
        fields.push(RawField::from_decoded_wire(
            field_number,
            value,
            buf[start..pos].to_vec(),
        ));
    }

    Ok((RawMessage { fields }, stats))
}

/// Represents `ArchiveHeaderEntry` (archive header entry) in `projector`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveHeaderEntry {
    pub id: ObjectId,
    pub primary_type: u32,
    pub payload_offset: usize,
    pub payload_len: usize,
}

/// Computes or performs `scan_archive_headers_only` in `projector`.
pub fn scan_archive_headers_only(
    uncompressed_stream: &[u8],
) -> Result<Vec<ArchiveHeaderEntry>, WireError> {
    let mut pos = 0usize;
    let mut headers = Vec::new();
    let ai_mask = ColumnMask::from_fields(&[1, 2]);
    let mi_mask = ColumnMask::from_fields(&[1, 3]);

    while pos < uncompressed_stream.len() {
        if headers.len() >= MAX_ARCHIVE_RECORDS {
            return Err(WireError::RecordCountExceeded);
        }
        let ai_len = usize::try_from(read_varint_u64(uncompressed_stream, &mut pos)?)
            .map_err(|_| WireError::VarintOverflow)?;
        let ai_end = pos.checked_add(ai_len).ok_or(WireError::UnexpectedEof)?;
        if ai_end > uncompressed_stream.len() {
            return Err(WireError::UnexpectedEof);
        }
        let (ai_msg, _) = decode_projected_message(&uncompressed_stream[pos..ai_end], ai_mask)?;
        pos = ai_end;

        let id = ObjectId(
            ai_msg
                .get_varint(1)
                .ok_or(WireError::MissingRequiredField("ArchiveInfo.identifier"))?,
        );
        let mut primary_type = 0u32;
        let first_payload_offset = pos;
        let mut total_payload_len = 0usize;

        for (idx, mi_bytes) in ai_msg.get_all_bytes(2).into_iter().enumerate() {
            let (mi_msg, _) = decode_projected_message(mi_bytes, mi_mask)?;
            let mtype = mi_msg
                .get_varint(1)
                .ok_or(WireError::MissingRequiredField("MessageInfo.type"))?
                as u32;
            let mlen = usize::try_from(
                mi_msg
                    .get_varint(3)
                    .ok_or(WireError::MissingRequiredField("MessageInfo.length"))?,
            )
            .map_err(|_| WireError::VarintOverflow)?;
            if idx == 0 {
                primary_type = mtype;
            }
            let next_pos = pos.checked_add(mlen).ok_or(WireError::UnexpectedEof)?;
            if next_pos > uncompressed_stream.len() {
                return Err(WireError::UnexpectedEof);
            }
            pos = next_pos;
            total_payload_len = total_payload_len
                .checked_add(mlen)
                .ok_or(WireError::VarintOverflow)?;
        }

        headers.push(ArchiveHeaderEntry {
            id,
            primary_type,
            payload_offset: first_payload_offset,
            payload_len: total_payload_len,
        });
    }

    Ok(headers)
}
