#![forbid(unsafe_code)]

//! Native `TST.MergeRegionMapArchive` (`DataStore.f13`) decoder with fail-closed bounds and
//! overlap validation.

use crate::merge_border::{MergeConflictError, MergeOccupancyMap, MergeRegion};
use crate::tst_formula::TableUidMap;
use crate::tst_wire_common::{decode_wire_msg_bounded, NativeTableWireError, Uuid128};
use pgx2_contracts::{BudgetViolation, SecurityBudget};
use pgx2_wire::RawMessage;

/// Decoded native merge region table together with its validated [`MergeOccupancyMap`].
#[non_exhaustive]
#[derive(Debug, Clone)]
pub struct DecodedMergeRegionMap {
    /// Validated non-overlapping merge regions in deterministic order.
    pub regions: Vec<MergeRegion>,
    /// Pre-populated bitset occupancy map for `O(1)` role and straddle queries.
    pub occupancy: MergeOccupancyMap,
}

/// Decodes a native `TST.MergeRegionMapArchive` (`DataStore.f13`) message, validating every
/// region against `sheet_rows x sheet_cols`, `SecurityBudget`, and overlap invariants.
pub fn decode_merge_region_map_f13(
    bytes: &[u8],
    sheet_rows: u32,
    sheet_cols: u32,
    uid_map: Option<&TableUidMap>,
    budget: &SecurityBudget,
) -> Result<DecodedMergeRegionMap, NativeTableWireError> {
    budget.validate()?;
    budget.check_table_cells(sheet_rows, sheet_cols)?;
    let msg = decode_wire_msg_bounded(bytes, budget)?;

    let raw_ranges = msg.get_all_bytes(1);
    let max_cells = budget.max_table_cells();
    if raw_ranges.len() > max_cells {
        return Err(NativeTableWireError::Budget(
            BudgetViolation::TableCellBudgetExceeded {
                rows: raw_ranges.len() as u32,
                cols: 1,
                limit: max_cells,
            },
        ));
    }

    let mut occupancy = MergeOccupancyMap::new(sheet_rows, sheet_cols);
    let mut regions = Vec::with_capacity(raw_ranges.len());
    let mut covered_total = 0usize;

    for rb in raw_ranges {
        let rm = RawMessage::decode(rb)?;
        let region = decode_single_merge_range(&rm, uid_map)?;

        let span_cells = (region.row_span as usize)
            .checked_mul(region.col_span as usize)
            .ok_or(NativeTableWireError::MalformedPayload(
                "MergeRegion.span_overflow",
            ))?;
        covered_total = covered_total.saturating_add(span_cells);
        if covered_total > max_cells {
            return Err(NativeTableWireError::Budget(
                BudgetViolation::TableCellBudgetExceeded {
                    rows: sheet_rows,
                    cols: sheet_cols,
                    limit: max_cells,
                },
            ));
        }

        let end_row = region
            .start_row
            .checked_add((region.row_span as u32).saturating_sub(1))
            .ok_or(NativeTableWireError::MalformedPayload(
                "MergeRegion.row_overflow",
            ))?;
        let end_col = region
            .start_col
            .checked_add((region.col_span as u32).saturating_sub(1))
            .ok_or(NativeTableWireError::MalformedPayload(
                "MergeRegion.col_overflow",
            ))?;

        if end_row >= sheet_rows || end_col >= sheet_cols {
            return Err(NativeTableWireError::MergeConflict(
                MergeConflictError::OutOfBounds {
                    region,
                    sheet_rows,
                    sheet_cols,
                },
            ));
        }

        if !region.is_trivial() {
            occupancy.add_merge(region)?;
            regions.push(region);
        }
    }

    Ok(DecodedMergeRegionMap { regions, occupancy })
}

fn decode_single_merge_range(
    rm: &RawMessage,
    uid_map: Option<&TableUidMap>,
) -> Result<MergeRegion, NativeTableWireError> {
    let (origin_row, origin_col) = if let Some(origin_bytes) = rm.get_bytes(1) {
        let om = RawMessage::decode(origin_bytes)?;
        if let (Some(ru_b), Some(cu_b)) = (om.get_bytes(1), om.get_bytes(2)) {
            let ruid = Uuid128::decode_tsp_uuid(ru_b)?;
            let cuid = Uuid128::decode_tsp_uuid(cu_b)?;
            let map = uid_map.ok_or(NativeTableWireError::UnresolvedUid {
                upper: ruid.upper,
                lower: ruid.lower,
            })?;
            let r = map
                .resolve_row(ruid)
                .ok_or(NativeTableWireError::UnresolvedUid {
                    upper: ruid.upper,
                    lower: ruid.lower,
                })?;
            let c = map
                .resolve_col(cuid)
                .ok_or(NativeTableWireError::UnresolvedUid {
                    upper: cuid.upper,
                    lower: cuid.lower,
                })?;
            (r, c)
        } else if let Some(packed) = om.get_varint(1) {
            if let Some(col_explicit) = om.get_varint(2) {
                (packed as u32, col_explicit as u32)
            } else {
                let packed32 = packed as u32;
                ((packed32 >> 16) & 0xFFFF, packed32 & 0xFFFF)
            }
        } else {
            return Err(NativeTableWireError::MalformedPayload("MergeRange.origin"));
        }
    } else if let (Some(r), Some(c)) = (rm.get_varint(1), rm.get_varint(2)) {
        (r as u32, c as u32)
    } else {
        return Err(NativeTableWireError::MalformedPayload("MergeRange.origin"));
    };

    let (row_span_u64, col_span_u64) = if let Some(sz_bytes) = rm.get_bytes(2) {
        let sm = RawMessage::decode(sz_bytes)?;
        let num_cols = sm
            .get_varint(1)
            .ok_or(NativeTableWireError::MalformedPayload(
                "MergeRange.size.num_cols",
            ))?;
        let num_rows = sm
            .get_varint(2)
            .ok_or(NativeTableWireError::MalformedPayload(
                "MergeRange.size.num_rows",
            ))?;
        (num_rows, num_cols)
    } else if let (Some(rs), Some(cs)) = (rm.get_varint(3), rm.get_varint(4)) {
        (rs, cs)
    } else {
        return Err(NativeTableWireError::MalformedPayload("MergeRange.size"));
    };

    if row_span_u64 == 0 || col_span_u64 == 0 {
        return Err(NativeTableWireError::MalformedPayload(
            "MergeRange.zero_span",
        ));
    }
    let row_span = u16::try_from(row_span_u64)
        .map_err(|_| NativeTableWireError::MalformedPayload("MergeRange.row_span_u16"))?;
    let col_span = u16::try_from(col_span_u64)
        .map_err(|_| NativeTableWireError::MalformedPayload("MergeRange.col_span_u16"))?;

    Ok(MergeRegion::new(origin_row, origin_col, row_span, col_span))
}
