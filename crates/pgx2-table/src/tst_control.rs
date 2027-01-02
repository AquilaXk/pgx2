#![forbid(unsafe_code)]

//! Native `DataStore.f21` (`TST.CellSpecArchive`) and `6206` (`TST.PopUpMenuModel`) cell control
//! widget decoder with `SecurityBudget` bounds.

use crate::tst_wire_common::{decode_wire_msg_bounded, NativeTableWireError};
use pgx2_calc::{apple_2001_seconds_to_serial_days, format_clean_f64, CalcValue};
use pgx2_contracts::{BudgetViolation, SecurityBudget};
use pgx2_wire::{decode_reference, RawMessage};
use std::collections::BTreeMap;

/// Native `TST.PopUpMenuModel` message type identifier (`6206`).
pub const MSG_TST_POPUP_MENU_MODEL: u32 = 6206;

/// Interaction type code for stepper controls in `TST.CellSpecArchive.f1`.
pub const CELL_SPEC_INTERACTION_STEPPER: u32 = 4;
/// Interaction type code for slider controls in `TST.CellSpecArchive.f1`.
pub const CELL_SPEC_INTERACTION_SLIDER: u32 = 5;
/// Interaction type code for star-rating controls in `TST.CellSpecArchive.f1`.
pub const CELL_SPEC_INTERACTION_STAR_RATING: u32 = 6;
/// Interaction type code for pop-up menu controls in `TST.CellSpecArchive.f1`.
pub const CELL_SPEC_INTERACTION_POPUP_MENU: u32 = 7;
/// Interaction type code for checkbox controls in `TST.CellSpecArchive.f1`.
pub const CELL_SPEC_INTERACTION_CHECKBOX: u32 = 8;

const MAX_POPUP_MENU_ITEMS: usize = 1_024;
const MAX_POPUP_ITEM_BYTES: usize = 1_024;

/// Single slot inside a `TST.PopUpMenuModel` (`6206`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub enum PopUpMenuItem {
    /// Blank sentinel slot (typically slot `0` in native archives).
    #[default]
    Nil,
    /// Text menu item.
    Text(String),
    /// Numeric menu item.
    Number(f64),
    /// Boolean menu item.
    Bool(bool),
    /// Date serial menu item (days since spreadsheet epoch).
    DateSerial(f64),
}

impl PopUpMenuItem {
    /// Returns `true` when this slot is the `NIL` blank sentinel.
    pub const fn is_nil(&self) -> bool {
        matches!(self, Self::Nil)
    }

    /// Formats this menu item as a human-readable display string.
    pub fn display_text(&self) -> String {
        match self {
            Self::Nil => String::new(),
            Self::Text(s) => s.clone(),
            Self::Number(n) => format_clean_f64(*n),
            Self::Bool(b) => {
                if *b {
                    "TRUE".to_string()
                } else {
                    "FALSE".to_string()
                }
            }
            Self::DateSerial(serial) => CalcValue::DateSerial(*serial).display_text(),
        }
    }
}

/// Decoded `TST.PopUpMenuModel` (`6206`) item table preserving native `NIL` slot `0`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PopUpMenuModel {
    /// Ordered menu item slots; native archives place `PopUpMenuItem::Nil` at index `0`.
    pub items: Vec<PopUpMenuItem>,
    /// Whether new cells initialize with the first non-blank item (`f7`).
    pub start_with_first: bool,
}

impl PopUpMenuModel {
    /// Returns the menu item at `index` when in bounds.
    pub fn item_at(&self, index: usize) -> Option<&PopUpMenuItem> {
        self.items.get(index)
    }

    /// Returns the display text for `index`, or `None` when out of bounds or `PopUpMenuItem::Nil`.
    pub fn display_text_for_index(&self, index: usize) -> Option<String> {
        let item = self.items.get(index)?;
        if item.is_nil() {
            None
        } else {
            Some(item.display_text())
        }
    }

    /// Counts non-`Nil` selectable menu items.
    pub fn non_nil_count(&self) -> usize {
        self.items.iter().filter(|it| !it.is_nil()).count()
    }
}

/// Decoded cell control widget kind from `TST.CellSpecArchive`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub enum CellControlKind {
    /// No interactive cell control widget.
    #[default]
    None,
    /// Numeric stepper control (`interaction_type = 4`).
    Stepper {
        /// Minimum allowed value.
        min: f64,
        /// Maximum allowed value.
        max: f64,
        /// Step increment (`> 0.0`).
        increment: f64,
    },
    /// Horizontal slider control (`interaction_type = 5`).
    Slider {
        /// Minimum allowed value.
        min: f64,
        /// Maximum allowed value.
        max: f64,
        /// Step increment (`> 0.0`).
        increment: f64,
    },
    /// Star rating widget (`interaction_type = 6`).
    StarRating {
        /// Maximum number of stars (`1..=5`).
        max_stars: u8,
    },
    /// Pop-up menu chooser widget (`interaction_type = 7`).
    PopUpMenu(PopUpMenuModel),
    /// Boolean checkbox widget (`interaction_type = 8`).
    Checkbox,
}

/// Decoded `TST.CellSpecArchive` (`DataStore.f21`) cell control specification.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NativeCellControlSpec {
    /// Raw wire `interaction_type` enum code (`4..=8` for interactive controls).
    pub interaction_type: u32,
    /// Decoded control kind and bounds/menu payload.
    pub kind: CellControlKind,
    /// Referenced `TST.PopUpMenuModel` (`6206`) object ID when decoded from `f6`.
    pub popup_model_ref_id: Option<u64>,
}

impl NativeCellControlSpec {
    /// Computes the clamped `[0.0, 1.0]` normalized track fraction for slider, stepper, or star controls.
    pub fn normalized_fraction(&self, value: f64) -> Option<f32> {
        if !value.is_finite() {
            return None;
        }
        match &self.kind {
            CellControlKind::Slider { min, max, .. }
            | CellControlKind::Stepper { min, max, .. } => {
                let span = *max - *min;
                if !span.is_finite() || span <= 0.0 {
                    Some(0.0)
                } else {
                    Some(((value - *min) / span).clamp(0.0, 1.0) as f32)
                }
            }
            CellControlKind::StarRating { max_stars } => {
                let max_f = (*max_stars).max(1) as f64;
                Some((value / max_f).clamp(0.0, 1.0) as f32)
            }
            _ => None,
        }
    }

    /// Computes `(filled_stars, max_stars)` for a star-rating control.
    pub fn star_count(&self, value: f64) -> Option<(u8, u8)> {
        if let CellControlKind::StarRating { max_stars } = self.kind {
            let total = max_stars.clamp(1, 5);
            let filled = if value.is_finite() {
                value.round().clamp(0.0, total as f64) as u8
            } else {
                0
            };
            Some((filled, total))
        } else {
            None
        }
    }

    /// Resolves the visible label for a pop-up menu cell value, honoring native `NIL` slot `0`.
    pub fn popup_display_text(&self, val: &CalcValue) -> Option<String> {
        let CellControlKind::PopUpMenu(ref model) = self.kind else {
            return None;
        };
        match val.scalar() {
            CalcValue::Empty => None,
            CalcValue::Text(s) => {
                if s.is_empty() {
                    None
                } else {
                    Some(s)
                }
            }
            CalcValue::Number(n) if n.is_finite() && n >= 0.0 => {
                let idx = n.round();
                if idx > (usize::MAX as f64) {
                    return None;
                }
                model.display_text_for_index(idx as usize)
            }
            other => {
                let txt = other.display_text();
                if txt.is_empty() {
                    None
                } else {
                    Some(txt)
                }
            }
        }
    }
}

fn decode_popup_cell_value(bytes: &[u8]) -> Result<PopUpMenuItem, NativeTableWireError> {
    let cv = RawMessage::decode(bytes)?;
    let kind = cv.get_varint(1).unwrap_or(0);
    match kind {
        0 => Ok(PopUpMenuItem::Nil),
        1 => {
            let b = if let Some(sub) = cv.get_bytes(2) {
                RawMessage::decode(sub)
                    .ok()
                    .and_then(|m| m.get_bool(1))
                    .unwrap_or(false)
            } else {
                cv.get_bool(2).unwrap_or(false)
            };
            Ok(PopUpMenuItem::Bool(b))
        }
        2 => {
            let raw_sec = if let Some(sub) = cv.get_bytes(3) {
                RawMessage::decode(sub)
                    .ok()
                    .and_then(|m| m.get_f64(1))
                    .filter(|v| v.is_finite())
                    .unwrap_or(0.0)
            } else {
                cv.get_f64(3).filter(|v| v.is_finite()).unwrap_or(0.0)
            };
            Ok(PopUpMenuItem::DateSerial(
                apple_2001_seconds_to_serial_days(raw_sec),
            ))
        }
        3 => {
            let n = if let Some(sub) = cv.get_bytes(4) {
                RawMessage::decode(sub)
                    .ok()
                    .and_then(|m| m.get_f64(1))
                    .filter(|v| v.is_finite())
                    .unwrap_or(0.0)
            } else {
                cv.get_f64(4).filter(|v| v.is_finite()).unwrap_or(0.0)
            };
            Ok(PopUpMenuItem::Number(n))
        }
        4 => {
            let text = if let Some(sub) = cv.get_bytes(5) {
                if let Ok(sm) = RawMessage::decode(sub) {
                    if let Some(s) = sm.get_str(1)? {
                        s.to_string()
                    } else if let Ok(plain) = std::str::from_utf8(sub) {
                        plain.to_string()
                    } else {
                        String::new()
                    }
                } else {
                    std::str::from_utf8(sub)
                        .map_err(|_| NativeTableWireError::MalformedPayload("PopUpMenuItem.utf8"))?
                        .to_string()
                }
            } else {
                String::new()
            };
            if text.len() > MAX_POPUP_ITEM_BYTES {
                return Err(NativeTableWireError::MalformedPayload(
                    "PopUpMenuModel.item_too_long",
                ));
            }
            Ok(PopUpMenuItem::Text(text))
        }
        _ => Err(NativeTableWireError::MalformedPayload(
            "PopUpMenuModel.unknown_cell_value_type",
        )),
    }
}

/// Decodes a `TST.PopUpMenuModel` (`6206`) message bounded by `SecurityBudget`.
pub fn decode_popup_menu_model_6206(
    bytes: &[u8],
    start_with_first: bool,
    budget: &SecurityBudget,
) -> Result<PopUpMenuModel, NativeTableWireError> {
    let msg = decode_wire_msg_bounded(bytes, budget)?;
    let raw_items = msg.get_all_bytes(1);
    let max_items = budget.max_table_cells().min(MAX_POPUP_MENU_ITEMS);
    if raw_items.len() > max_items {
        return Err(NativeTableWireError::Budget(
            BudgetViolation::TableCellBudgetExceeded {
                rows: raw_items.len() as u32,
                cols: 1,
                limit: max_items,
            },
        ));
    }
    let mut items = Vec::with_capacity(raw_items.len());
    for ib in raw_items {
        items.push(decode_popup_cell_value(ib)?);
    }
    Ok(PopUpMenuModel {
        items,
        start_with_first,
    })
}

fn validate_range_bounds(
    raw_min: Option<f64>,
    raw_max: Option<f64>,
    raw_inc: Option<f64>,
    default_min: f64,
    default_max: f64,
    default_inc: f64,
) -> Result<(f64, f64, f64), NativeTableWireError> {
    let min = match raw_min {
        Some(v) if v.is_finite() => v,
        Some(_) => {
            return Err(NativeTableWireError::MalformedPayload(
                "CellSpec.non_finite_bound",
            ))
        }
        None => default_min,
    };
    let max = match raw_max {
        Some(v) if v.is_finite() => v,
        Some(_) => {
            return Err(NativeTableWireError::MalformedPayload(
                "CellSpec.non_finite_bound",
            ))
        }
        None => default_max,
    };
    if min > max {
        return Err(NativeTableWireError::MalformedPayload(
            "CellSpec.inverted_bounds",
        ));
    }
    let increment = match raw_inc {
        Some(v) if v.is_finite() && v > 0.0 => v,
        Some(_) => {
            return Err(NativeTableWireError::MalformedPayload(
                "CellSpec.invalid_increment",
            ))
        }
        None => default_inc,
    };
    Ok((min, max, increment))
}

/// Decodes a `TST.CellSpecArchive` message, optionally resolving `f6` `TST.PopUpMenuModel` (`6206`)
/// object references via `resolve_popup`.
pub fn decode_cell_spec_archive_with_resolver<FPopup>(
    bytes: &[u8],
    budget: &SecurityBudget,
    mut resolve_popup: FPopup,
) -> Result<NativeCellControlSpec, NativeTableWireError>
where
    FPopup: FnMut(u64) -> Option<Vec<u8>>,
{
    let msg = decode_wire_msg_bounded(bytes, budget)?;
    let interaction_type = msg.get_varint(1).unwrap_or(0) as u32;
    let mut popup_model_ref_id = None;

    let kind = match interaction_type {
        CELL_SPEC_INTERACTION_STEPPER => {
            let (min, max, increment) = validate_range_bounds(
                msg.get_f64(3),
                msg.get_f64(4),
                msg.get_f64(5),
                0.0,
                100.0,
                1.0,
            )?;
            CellControlKind::Stepper {
                min,
                max,
                increment,
            }
        }
        CELL_SPEC_INTERACTION_SLIDER => {
            let (min, max, increment) = validate_range_bounds(
                msg.get_f64(3),
                msg.get_f64(4),
                msg.get_f64(5),
                0.0,
                100.0,
                1.0,
            )?;
            CellControlKind::Slider {
                min,
                max,
                increment,
            }
        }
        CELL_SPEC_INTERACTION_STAR_RATING => {
            let max_stars = match msg.get_f64(4) {
                Some(v) if v.is_finite() => (v.round() as i64).clamp(1, 5) as u8,
                Some(_) => {
                    return Err(NativeTableWireError::MalformedPayload(
                        "CellSpec.non_finite_bound",
                    ))
                }
                None => 5,
            };
            CellControlKind::StarRating { max_stars }
        }
        CELL_SPEC_INTERACTION_POPUP_MENU => {
            let start_with_first = msg.get_bool(7).unwrap_or(false);
            let model = if let Some(raw_f6) = msg.get_bytes(6) {
                let decoded_ref = decode_reference(raw_f6).ok();
                if let Some(oid) = decoded_ref {
                    popup_model_ref_id = Some(oid.0);
                    if let Some(obj_bytes) = resolve_popup(oid.0) {
                        decode_popup_menu_model_6206(&obj_bytes, start_with_first, budget)?
                    } else if RawMessage::decode(raw_f6)
                        .ok()
                        .is_some_and(|m| !m.get_all_bytes(1).is_empty())
                    {
                        popup_model_ref_id = None;
                        decode_popup_menu_model_6206(raw_f6, start_with_first, budget)?
                    } else {
                        PopUpMenuModel {
                            items: Vec::new(),
                            start_with_first,
                        }
                    }
                } else {
                    decode_popup_menu_model_6206(raw_f6, start_with_first, budget)?
                }
            } else {
                PopUpMenuModel {
                    items: Vec::new(),
                    start_with_first,
                }
            };
            CellControlKind::PopUpMenu(model)
        }
        CELL_SPEC_INTERACTION_CHECKBOX => CellControlKind::Checkbox,
        _ => CellControlKind::None,
    };

    Ok(NativeCellControlSpec {
        interaction_type,
        kind,
        popup_model_ref_id,
    })
}

/// Decodes a `TST.CellSpecArchive` message with inline `TST.PopUpMenuModel` support.
pub fn decode_cell_spec_archive(
    bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<NativeCellControlSpec, NativeTableWireError> {
    decode_cell_spec_archive_with_resolver(bytes, budget, |_| None)
}

/// Decodes a `DataStore.f21` control cell-spec `TST.TableDataListArchive` into
/// `key -> NativeCellControlSpec`, resolving referenced `6206` pop-up models via `resolve_popup`.
pub fn decode_control_datalist_f21_with_resolver<FPopup>(
    bytes: &[u8],
    budget: &SecurityBudget,
    mut resolve_popup: FPopup,
) -> Result<BTreeMap<u32, NativeCellControlSpec>, NativeTableWireError>
where
    FPopup: FnMut(u64) -> Option<Vec<u8>>,
{
    let dl = decode_wire_msg_bounded(bytes, budget)?;
    let entries = dl.get_all_bytes(3);
    let max_entries = budget.max_table_cells();
    if entries.len() > max_entries {
        return Err(NativeTableWireError::Budget(
            BudgetViolation::TableCellBudgetExceeded {
                rows: entries.len() as u32,
                cols: 1,
                limit: max_entries,
            },
        ));
    }
    let mut out = BTreeMap::new();
    for eb in entries {
        let em = RawMessage::decode(eb)?;
        let key = em
            .get_varint(1)
            .ok_or(NativeTableWireError::MalformedPayload("DataList.f21.key"))?
            as u32;
        if let Some(spec_bytes) = em
            .get_bytes(10)
            .or_else(|| em.get_bytes(8))
            .or_else(|| em.get_bytes(4))
        {
            let spec =
                decode_cell_spec_archive_with_resolver(spec_bytes, budget, &mut resolve_popup)?;
            out.insert(key, spec);
        }
    }
    Ok(out)
}

/// Decodes a `DataStore.f21` control cell-spec `TST.TableDataListArchive` without external object resolution.
pub fn decode_control_datalist_f21(
    bytes: &[u8],
    budget: &SecurityBudget,
) -> Result<BTreeMap<u32, NativeCellControlSpec>, NativeTableWireError> {
    decode_control_datalist_f21_with_resolver(bytes, budget, |_| None)
}
