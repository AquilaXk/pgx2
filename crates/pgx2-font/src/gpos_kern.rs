#![forbid(unsafe_code)]

//! Cached, fail-closed OpenType `GPOS` `kern` PairPos (Format 1 & Format 2) kerning lookup.

use crate::sfnt::{be_i16_at, be_u16_at, be_u32_at, FontError, SfntTag};
use pgx2_contracts::SecurityBudget;

const MAX_GPOS_FEATURES: usize = 4096;
const MAX_GPOS_LOOKUPS: usize = 4096;
const MAX_KERN_LOOKUPS: usize = 64;
const MAX_SUBTABLES_PER_LOOKUP: usize = 64;
const MAX_TOTAL_SUBTABLES: usize = 128;

#[derive(Debug, Clone, Copy)]
enum GposPairFormat {
    Format1 {
        pair_set_count: u16,
    },
    Format2 {
        class_def1_off: usize,
        class_def2_off: usize,
        class1_count: usize,
        class2_count: usize,
    },
}

#[derive(Debug, Clone, Copy)]
struct GposPairSubtable {
    subtable_off: usize,
    coverage_off: usize,
    vf1: u16,
    vf2: u16,
    len1: usize,
    len2: usize,
    format: GposPairFormat,
}

#[derive(Debug, Clone)]
struct GposPairLookup {
    subtables: Vec<GposPairSubtable>,
}

/// Pre-validated OpenType `GPOS` horizontal `kern` PairPos lookup index.
///
/// Stores only validated offsets into the font's `GPOS` table so lookups execute in
/// O(log N) / O(1) with zero per-lookup heap allocations and strict bounds safety.
#[doc(hidden)]
#[derive(Debug, Clone, Default)]
pub struct GposKernTable {
    lookups: Vec<GposPairLookup>,
}

impl GposKernTable {
    /// Parses and validates all horizontal `kern` PairPos (Format 1 and Format 2,
    /// including LookupType 9 Extension Positioning) subtables in `gpos_raw`.
    ///
    /// Returns `Err(FontError::CorruptTable)` fail-closed if the `GPOS` header,
    /// feature list, lookup list, coverage, class definition, or pair arrays are
    /// truncated, overflow offsets, or exceed safety limits.
    pub fn parse(gpos_raw: &[u8], budget: &SecurityBudget) -> Result<Self, FontError> {
        budget.validate()?;
        if gpos_raw.len() < 10 {
            return Err(FontError::CorruptTable {
                tag: SfntTag::GPOS,
                detail: "GPOS table under 10 bytes",
            });
        }
        let major = be_u16_at(gpos_raw, 0).ok_or(FontError::CorruptTable {
            tag: SfntTag::GPOS,
            detail: "truncated GPOS major version",
        })?;
        let minor = be_u16_at(gpos_raw, 2).ok_or(FontError::CorruptTable {
            tag: SfntTag::GPOS,
            detail: "truncated GPOS minor version",
        })?;
        if major != 1 || minor > 1 {
            return Err(FontError::UnsupportedTableVersion {
                tag: SfntTag::GPOS,
                major,
                minor,
            });
        }
        let script_list_off = be_u16_at(gpos_raw, 4).ok_or(FontError::CorruptTable {
            tag: SfntTag::GPOS,
            detail: "truncated GPOS scriptListOffset",
        })? as usize;
        let feature_list_off = be_u16_at(gpos_raw, 6).ok_or(FontError::CorruptTable {
            tag: SfntTag::GPOS,
            detail: "truncated GPOS featureListOffset",
        })? as usize;
        let lookup_list_off = be_u16_at(gpos_raw, 8).ok_or(FontError::CorruptTable {
            tag: SfntTag::GPOS,
            detail: "truncated GPOS lookupListOffset",
        })? as usize;
        if script_list_off >= gpos_raw.len()
            || feature_list_off >= gpos_raw.len()
            || lookup_list_off >= gpos_raw.len()
        {
            return Err(FontError::CorruptTable {
                tag: SfntTag::GPOS,
                detail: "GPOS top-level list offset out of bounds",
            });
        }

        let feat_cnt = be_u16_at(gpos_raw, feature_list_off).ok_or(FontError::CorruptTable {
            tag: SfntTag::GPOS,
            detail: "truncated GPOS FeatureList count",
        })? as usize;
        if feat_cnt > MAX_GPOS_FEATURES {
            return Err(FontError::CorruptTable {
                tag: SfntTag::GPOS,
                detail: "GPOS FeatureList count exceeds safety cap",
            });
        }
        let feat_end = feature_list_off
            .checked_add(2)
            .and_then(|v| v.checked_add(feat_cnt.checked_mul(6)?))
            .ok_or(FontError::CorruptTable {
                tag: SfntTag::GPOS,
                detail: "GPOS FeatureList offset overflow",
            })?;
        if feat_end > gpos_raw.len() {
            return Err(FontError::CorruptTable {
                tag: SfntTag::GPOS,
                detail: "GPOS FeatureList truncated",
            });
        }

        let kern_tag = SfntTag::KERN;
        let mut kern_lookup_indices: Vec<u16> = Vec::new();
        for i in 0..feat_cnt {
            let rec = feature_list_off + 2 + i * 6;
            let tag = SfntTag(be_u32_at(gpos_raw, rec).ok_or(FontError::CorruptTable {
                tag: SfntTag::GPOS,
                detail: "truncated GPOS FeatureRecord tag",
            })?);
            if tag != kern_tag {
                continue;
            }
            let rel = be_u16_at(gpos_raw, rec + 4).ok_or(FontError::CorruptTable {
                tag: SfntTag::GPOS,
                detail: "truncated GPOS FeatureRecord offset",
            })? as usize;
            let f_off = feature_list_off
                .checked_add(rel)
                .ok_or(FontError::CorruptTable {
                    tag: SfntTag::GPOS,
                    detail: "GPOS Feature table offset overflow",
                })?;
            let l_cnt =
                be_u16_at(gpos_raw, f_off.saturating_add(2)).ok_or(FontError::CorruptTable {
                    tag: SfntTag::GPOS,
                    detail: "GPOS Feature table lookupCount out of bounds",
                })? as usize;
            let list_end = f_off
                .checked_add(4)
                .and_then(|v| v.checked_add(l_cnt.checked_mul(2)?))
                .ok_or(FontError::CorruptTable {
                    tag: SfntTag::GPOS,
                    detail: "GPOS Feature lookup list overflow",
                })?;
            if list_end > gpos_raw.len() {
                return Err(FontError::CorruptTable {
                    tag: SfntTag::GPOS,
                    detail: "GPOS Feature lookup indices truncated",
                });
            }
            for k in 0..l_cnt {
                let idx =
                    be_u16_at(gpos_raw, f_off + 4 + k * 2).ok_or(FontError::CorruptTable {
                        tag: SfntTag::GPOS,
                        detail: "truncated GPOS Feature lookup index",
                    })?;
                if !kern_lookup_indices.contains(&idx) {
                    if kern_lookup_indices.len() >= MAX_KERN_LOOKUPS {
                        return Err(FontError::CorruptTable {
                            tag: SfntTag::GPOS,
                            detail: "GPOS kern lookup count exceeds safety cap",
                        });
                    }
                    kern_lookup_indices.push(idx);
                }
            }
        }
        kern_lookup_indices.sort_unstable();

        if kern_lookup_indices.is_empty() {
            return Ok(Self {
                lookups: Vec::new(),
            });
        }

        let lookup_cnt = be_u16_at(gpos_raw, lookup_list_off).ok_or(FontError::CorruptTable {
            tag: SfntTag::GPOS,
            detail: "truncated GPOS LookupList count",
        })? as usize;
        if lookup_cnt > MAX_GPOS_LOOKUPS {
            return Err(FontError::CorruptTable {
                tag: SfntTag::GPOS,
                detail: "GPOS LookupList count exceeds safety cap",
            });
        }
        let lookup_dir_end = lookup_list_off
            .checked_add(2)
            .and_then(|v| v.checked_add(lookup_cnt.checked_mul(2)?))
            .ok_or(FontError::CorruptTable {
                tag: SfntTag::GPOS,
                detail: "GPOS LookupList offset overflow",
            })?;
        if lookup_dir_end > gpos_raw.len() {
            return Err(FontError::CorruptTable {
                tag: SfntTag::GPOS,
                detail: "GPOS LookupList truncated",
            });
        }

        let mut lookups = Vec::with_capacity(kern_lookup_indices.len());
        let mut total_subtables = 0usize;

        for l_idx in kern_lookup_indices {
            if (l_idx as usize) >= lookup_cnt {
                return Err(FontError::CorruptTable {
                    tag: SfntTag::GPOS,
                    detail: "GPOS kern lookup index out of range",
                });
            }
            let l_rel = be_u16_at(gpos_raw, lookup_list_off + 2 + (l_idx as usize) * 2).ok_or(
                FontError::CorruptTable {
                    tag: SfntTag::GPOS,
                    detail: "truncated GPOS lookup offset",
                },
            )? as usize;
            let l_off = lookup_list_off
                .checked_add(l_rel)
                .ok_or(FontError::CorruptTable {
                    tag: SfntTag::GPOS,
                    detail: "GPOS lookup offset overflow",
                })?;
            let l_type = be_u16_at(gpos_raw, l_off).ok_or(FontError::CorruptTable {
                tag: SfntTag::GPOS,
                detail: "truncated GPOS lookupType",
            })?;
            let sub_cnt =
                be_u16_at(gpos_raw, l_off.saturating_add(4)).ok_or(FontError::CorruptTable {
                    tag: SfntTag::GPOS,
                    detail: "truncated GPOS subTableCount",
                })? as usize;
            if sub_cnt > MAX_SUBTABLES_PER_LOOKUP {
                return Err(FontError::CorruptTable {
                    tag: SfntTag::GPOS,
                    detail: "GPOS lookup subtable count exceeds safety cap",
                });
            }
            let sub_arr_end = l_off
                .checked_add(6)
                .and_then(|v| v.checked_add(sub_cnt.checked_mul(2)?))
                .ok_or(FontError::CorruptTable {
                    tag: SfntTag::GPOS,
                    detail: "GPOS lookup subtable array overflow",
                })?;
            if sub_arr_end > gpos_raw.len() {
                return Err(FontError::CorruptTable {
                    tag: SfntTag::GPOS,
                    detail: "GPOS lookup subtable offsets truncated",
                });
            }

            let mut parsed_subs = Vec::new();
            for s in 0..sub_cnt {
                let s_rel =
                    be_u16_at(gpos_raw, l_off + 6 + s * 2).ok_or(FontError::CorruptTable {
                        tag: SfntTag::GPOS,
                        detail: "truncated GPOS subtable offset",
                    })? as usize;
                let s_off = l_off.checked_add(s_rel).ok_or(FontError::CorruptTable {
                    tag: SfntTag::GPOS,
                    detail: "GPOS subtable offset overflow",
                })?;
                if s_off >= gpos_raw.len() {
                    return Err(FontError::CorruptTable {
                        tag: SfntTag::GPOS,
                        detail: "GPOS subtable offset out of bounds",
                    });
                }

                let (eff_type, eff_off) = if l_type == 9 {
                    let ext_fmt = be_u16_at(gpos_raw, s_off).ok_or(FontError::CorruptTable {
                        tag: SfntTag::GPOS,
                        detail: "truncated GPOS ExtensionPos format",
                    })?;
                    if ext_fmt != 1 {
                        return Err(FontError::CorruptTable {
                            tag: SfntTag::GPOS,
                            detail: "unsupported GPOS ExtensionPos format",
                        });
                    }
                    let ext_type =
                        be_u16_at(gpos_raw, s_off + 2).ok_or(FontError::CorruptTable {
                            tag: SfntTag::GPOS,
                            detail: "truncated GPOS ExtensionPos lookupType",
                        })?;
                    let ext_rel = be_u32_at(gpos_raw, s_off + 4).ok_or(FontError::CorruptTable {
                        tag: SfntTag::GPOS,
                        detail: "truncated GPOS ExtensionPos offset",
                    })? as usize;
                    let abs = s_off.checked_add(ext_rel).ok_or(FontError::CorruptTable {
                        tag: SfntTag::GPOS,
                        detail: "GPOS ExtensionPos offset overflow",
                    })?;
                    if ext_type == 9 || abs >= gpos_raw.len() {
                        return Err(FontError::CorruptTable {
                            tag: SfntTag::GPOS,
                            detail: "invalid GPOS ExtensionPos target",
                        });
                    }
                    (ext_type, abs)
                } else {
                    (l_type, s_off)
                };

                if eff_type != 2 {
                    continue;
                }
                total_subtables += 1;
                if total_subtables > MAX_TOTAL_SUBTABLES {
                    return Err(FontError::CorruptTable {
                        tag: SfntTag::GPOS,
                        detail: "GPOS PairPos subtable total exceeds safety cap",
                    });
                }
                parsed_subs.push(parse_pair_pos_subtable(gpos_raw, eff_off)?);
            }

            if !parsed_subs.is_empty() {
                lookups.push(GposPairLookup {
                    subtables: parsed_subs,
                });
            }
        }

        Ok(Self { lookups })
    }

    /// Returns `true` when at least one `GPOS` `kern` PairPos subtable is indexed.
    #[inline]
    pub fn has_subtables(&self) -> bool {
        !self.lookups.is_empty()
    }

    /// Returns total validated PairPos subtables indexed across `kern` lookups.
    #[inline]
    pub fn subtable_count(&self) -> usize {
        self.lookups.iter().map(|l| l.subtables.len()).sum()
    }

    /// Queries horizontal pair kerning adjustment in font design units for `(left_gid, right_gid)`.
    pub fn horizontal_kerning(&self, gpos_raw: &[u8], left_gid: u16, right_gid: u16) -> i16 {
        let mut total: i32 = 0;
        for lookup in &self.lookups {
            for sub in &lookup.subtables {
                if let Some(delta) = sub.query_pair(gpos_raw, left_gid, right_gid) {
                    total = total.saturating_add(delta);
                    break;
                }
            }
        }
        total.clamp(i16::MIN as i32, i16::MAX as i32) as i16
    }
}

#[inline]
fn value_record_byte_len(format: u16) -> usize {
    ((format & 0x00FF).count_ones() as usize) * 2
}

#[inline]
fn read_value_record_x_advance(raw: &[u8], mut off: usize, format: u16) -> Option<i32> {
    if (format & 0x0004) == 0 {
        return Some(0);
    }
    if (format & 0x0001) != 0 {
        off = off.checked_add(2)?;
    }
    if (format & 0x0002) != 0 {
        off = off.checked_add(2)?;
    }
    Some(be_i16_at(raw, off)? as i32)
}

fn validate_coverage_table(raw: &[u8], off: usize) -> Result<(), FontError> {
    let fmt = be_u16_at(raw, off).ok_or(FontError::CorruptTable {
        tag: SfntTag::GPOS,
        detail: "truncated GPOS Coverage format",
    })?;
    let cnt = be_u16_at(raw, off.saturating_add(2)).ok_or(FontError::CorruptTable {
        tag: SfntTag::GPOS,
        detail: "truncated GPOS Coverage count",
    })? as usize;
    let stride = match fmt {
        1 => 2usize,
        2 => 6usize,
        _ => {
            return Err(FontError::CorruptTable {
                tag: SfntTag::GPOS,
                detail: "unsupported GPOS Coverage format",
            });
        }
    };
    let end = off
        .checked_add(4)
        .and_then(|v| v.checked_add(cnt.checked_mul(stride)?))
        .ok_or(FontError::CorruptTable {
            tag: SfntTag::GPOS,
            detail: "GPOS Coverage bounds overflow",
        })?;
    if end > raw.len() {
        return Err(FontError::CorruptTable {
            tag: SfntTag::GPOS,
            detail: "GPOS Coverage table truncated",
        });
    }
    Ok(())
}

fn validate_class_def_table(raw: &[u8], off: usize) -> Result<(), FontError> {
    let fmt = be_u16_at(raw, off).ok_or(FontError::CorruptTable {
        tag: SfntTag::GPOS,
        detail: "truncated GPOS ClassDef format",
    })?;
    match fmt {
        1 => {
            let cnt = be_u16_at(raw, off.saturating_add(4)).ok_or(FontError::CorruptTable {
                tag: SfntTag::GPOS,
                detail: "truncated GPOS ClassDef Format 1 count",
            })? as usize;
            let end = off
                .checked_add(6)
                .and_then(|v| v.checked_add(cnt.checked_mul(2)?))
                .ok_or(FontError::CorruptTable {
                    tag: SfntTag::GPOS,
                    detail: "GPOS ClassDef Format 1 bounds overflow",
                })?;
            if end > raw.len() {
                return Err(FontError::CorruptTable {
                    tag: SfntTag::GPOS,
                    detail: "GPOS ClassDef Format 1 truncated",
                });
            }
            Ok(())
        }
        2 => {
            let cnt = be_u16_at(raw, off.saturating_add(2)).ok_or(FontError::CorruptTable {
                tag: SfntTag::GPOS,
                detail: "truncated GPOS ClassDef Format 2 count",
            })? as usize;
            let end = off
                .checked_add(4)
                .and_then(|v| v.checked_add(cnt.checked_mul(6)?))
                .ok_or(FontError::CorruptTable {
                    tag: SfntTag::GPOS,
                    detail: "GPOS ClassDef Format 2 bounds overflow",
                })?;
            if end > raw.len() {
                return Err(FontError::CorruptTable {
                    tag: SfntTag::GPOS,
                    detail: "GPOS ClassDef Format 2 truncated",
                });
            }
            Ok(())
        }
        _ => Err(FontError::CorruptTable {
            tag: SfntTag::GPOS,
            detail: "unsupported GPOS ClassDef format",
        }),
    }
}

fn parse_pair_pos_subtable(raw: &[u8], off: usize) -> Result<GposPairSubtable, FontError> {
    let fmt = be_u16_at(raw, off).ok_or(FontError::CorruptTable {
        tag: SfntTag::GPOS,
        detail: "truncated GPOS PairPos format",
    })?;
    let cov_rel = be_u16_at(raw, off.saturating_add(2)).ok_or(FontError::CorruptTable {
        tag: SfntTag::GPOS,
        detail: "truncated GPOS PairPos coverageOffset",
    })? as usize;
    let vf1 = be_u16_at(raw, off.saturating_add(4)).ok_or(FontError::CorruptTable {
        tag: SfntTag::GPOS,
        detail: "truncated GPOS PairPos valueFormat1",
    })?;
    let vf2 = be_u16_at(raw, off.saturating_add(6)).ok_or(FontError::CorruptTable {
        tag: SfntTag::GPOS,
        detail: "truncated GPOS PairPos valueFormat2",
    })?;
    let cov_off = off.checked_add(cov_rel).ok_or(FontError::CorruptTable {
        tag: SfntTag::GPOS,
        detail: "GPOS PairPos coverage offset overflow",
    })?;
    validate_coverage_table(raw, cov_off)?;
    let len1 = value_record_byte_len(vf1);
    let len2 = value_record_byte_len(vf2);

    match fmt {
        1 => {
            let pair_set_count =
                be_u16_at(raw, off.saturating_add(8)).ok_or(FontError::CorruptTable {
                    tag: SfntTag::GPOS,
                    detail: "truncated GPOS PairPos Format 1 pairSetCount",
                })?;
            let ps_arr_end = off
                .checked_add(10)
                .and_then(|v| v.checked_add((pair_set_count as usize).checked_mul(2)?))
                .ok_or(FontError::CorruptTable {
                    tag: SfntTag::GPOS,
                    detail: "GPOS PairPos Format 1 pairSet array overflow",
                })?;
            if ps_arr_end > raw.len() {
                return Err(FontError::CorruptTable {
                    tag: SfntTag::GPOS,
                    detail: "GPOS PairPos Format 1 pairSet array truncated",
                });
            }
            let rec_stride = 2usize
                .checked_add(len1)
                .and_then(|v| v.checked_add(len2))
                .ok_or(FontError::CorruptTable {
                    tag: SfntTag::GPOS,
                    detail: "GPOS PairPos Format 1 record stride overflow",
                })?;
            for i in 0..(pair_set_count as usize) {
                let ps_rel = be_u16_at(raw, off + 10 + i * 2).ok_or(FontError::CorruptTable {
                    tag: SfntTag::GPOS,
                    detail: "truncated GPOS PairSet offset",
                })? as usize;
                let ps_off = off.checked_add(ps_rel).ok_or(FontError::CorruptTable {
                    tag: SfntTag::GPOS,
                    detail: "GPOS PairSet offset overflow",
                })?;
                let pair_cnt = be_u16_at(raw, ps_off).ok_or(FontError::CorruptTable {
                    tag: SfntTag::GPOS,
                    detail: "truncated GPOS PairSet pairValueCount",
                })? as usize;
                let ps_end = ps_off
                    .checked_add(2)
                    .and_then(|v| v.checked_add(pair_cnt.checked_mul(rec_stride)?))
                    .ok_or(FontError::CorruptTable {
                        tag: SfntTag::GPOS,
                        detail: "GPOS PairSet record array overflow",
                    })?;
                if ps_end > raw.len() {
                    return Err(FontError::CorruptTable {
                        tag: SfntTag::GPOS,
                        detail: "GPOS PairSet record array truncated",
                    });
                }
            }
            Ok(GposPairSubtable {
                subtable_off: off,
                coverage_off: cov_off,
                vf1,
                vf2,
                len1,
                len2,
                format: GposPairFormat::Format1 { pair_set_count },
            })
        }
        2 => {
            let cls1_rel = be_u16_at(raw, off.saturating_add(8)).ok_or(FontError::CorruptTable {
                tag: SfntTag::GPOS,
                detail: "truncated GPOS PairPos Format 2 classDef1Offset",
            })? as usize;
            let cls2_rel =
                be_u16_at(raw, off.saturating_add(10)).ok_or(FontError::CorruptTable {
                    tag: SfntTag::GPOS,
                    detail: "truncated GPOS PairPos Format 2 classDef2Offset",
                })? as usize;
            let class1_count =
                be_u16_at(raw, off.saturating_add(12)).ok_or(FontError::CorruptTable {
                    tag: SfntTag::GPOS,
                    detail: "truncated GPOS PairPos Format 2 class1Count",
                })? as usize;
            let class2_count =
                be_u16_at(raw, off.saturating_add(14)).ok_or(FontError::CorruptTable {
                    tag: SfntTag::GPOS,
                    detail: "truncated GPOS PairPos Format 2 class2Count",
                })? as usize;
            let class_def1_off = off.checked_add(cls1_rel).ok_or(FontError::CorruptTable {
                tag: SfntTag::GPOS,
                detail: "GPOS PairPos Format 2 classDef1 overflow",
            })?;
            let class_def2_off = off.checked_add(cls2_rel).ok_or(FontError::CorruptTable {
                tag: SfntTag::GPOS,
                detail: "GPOS PairPos Format 2 classDef2 overflow",
            })?;
            validate_class_def_table(raw, class_def1_off)?;
            validate_class_def_table(raw, class_def2_off)?;

            let pair_stride = len1.checked_add(len2).ok_or(FontError::CorruptTable {
                tag: SfntTag::GPOS,
                detail: "GPOS PairPos Format 2 stride overflow",
            })?;
            let matrix_bytes = class1_count
                .checked_mul(class2_count)
                .and_then(|cells| cells.checked_mul(pair_stride))
                .ok_or(FontError::CorruptTable {
                    tag: SfntTag::GPOS,
                    detail: "GPOS PairPos Format 2 class matrix overflow",
                })?;
            let matrix_end = off
                .checked_add(16)
                .and_then(|v| v.checked_add(matrix_bytes))
                .ok_or(FontError::CorruptTable {
                    tag: SfntTag::GPOS,
                    detail: "GPOS PairPos Format 2 matrix end overflow",
                })?;
            if matrix_end > raw.len() {
                return Err(FontError::CorruptTable {
                    tag: SfntTag::GPOS,
                    detail: "GPOS PairPos Format 2 class matrix truncated",
                });
            }
            Ok(GposPairSubtable {
                subtable_off: off,
                coverage_off: cov_off,
                vf1,
                vf2,
                len1,
                len2,
                format: GposPairFormat::Format2 {
                    class_def1_off,
                    class_def2_off,
                    class1_count,
                    class2_count,
                },
            })
        }
        _ => Err(FontError::CorruptTable {
            tag: SfntTag::GPOS,
            detail: "unsupported GPOS PairPos format",
        }),
    }
}

impl GposPairSubtable {
    fn query_pair(&self, raw: &[u8], left_gid: u16, right_gid: u16) -> Option<i32> {
        let cov_idx = coverage_index(raw, self.coverage_off, left_gid)?;
        match self.format {
            GposPairFormat::Format1 { pair_set_count } => {
                if cov_idx >= pair_set_count {
                    return None;
                }
                let set_rel =
                    be_u16_at(raw, self.subtable_off + 10 + (cov_idx as usize) * 2)? as usize;
                let set_off = self.subtable_off.checked_add(set_rel)?;
                let pair_cnt = be_u16_at(raw, set_off)? as usize;
                let rec_stride = 2 + self.len1 + self.len2;
                let base = set_off + 2;
                if base.checked_add(pair_cnt.checked_mul(rec_stride)?)? > raw.len() {
                    return None;
                }
                let mut lo = 0usize;
                let mut hi = pair_cnt;
                while lo < hi {
                    let mid = (lo + hi) / 2;
                    let p = base + mid * rec_stride;
                    let g2 = be_u16_at(raw, p)?;
                    if right_gid < g2 {
                        hi = mid;
                    } else if right_gid > g2 {
                        lo = mid + 1;
                    } else {
                        let a1 = read_value_record_x_advance(raw, p + 2, self.vf1)?;
                        let a2 = read_value_record_x_advance(raw, p + 2 + self.len1, self.vf2)?;
                        return Some(a1.saturating_add(a2));
                    }
                }
                None
            }
            GposPairFormat::Format2 {
                class_def1_off,
                class_def2_off,
                class1_count,
                class2_count,
            } => {
                let c1 = class_of(raw, class_def1_off, left_gid) as usize;
                let c2 = class_of(raw, class_def2_off, right_gid) as usize;
                if c1 >= class1_count || c2 >= class2_count {
                    return None;
                }
                let pair_stride = self.len1 + self.len2;
                let cell = self.subtable_off.checked_add(16)?.checked_add(
                    (c1.checked_mul(class2_count)?.checked_add(c2)?).checked_mul(pair_stride)?,
                )?;
                let a1 = read_value_record_x_advance(raw, cell, self.vf1)?;
                let a2 = read_value_record_x_advance(raw, cell + self.len1, self.vf2)?;
                Some(a1.saturating_add(a2))
            }
        }
    }
}

#[inline]
fn coverage_index(raw: &[u8], off: usize, gid: u16) -> Option<u16> {
    let fmt = be_u16_at(raw, off)?;
    match fmt {
        1 => {
            let cnt = be_u16_at(raw, off + 2)? as usize;
            let base = off + 4;
            if base.checked_add(cnt.checked_mul(2)?)? > raw.len() {
                return None;
            }
            let mut lo = 0usize;
            let mut hi = cnt;
            while lo < hi {
                let mid = (lo + hi) / 2;
                let g = be_u16_at(raw, base + mid * 2)?;
                if gid < g {
                    hi = mid;
                } else if gid > g {
                    lo = mid + 1;
                } else {
                    return Some(mid as u16);
                }
            }
            None
        }
        2 => {
            let cnt = be_u16_at(raw, off + 2)? as usize;
            let base = off + 4;
            if base.checked_add(cnt.checked_mul(6)?)? > raw.len() {
                return None;
            }
            let mut lo = 0usize;
            let mut hi = cnt;
            while lo < hi {
                let mid = (lo + hi) / 2;
                let p = base + mid * 6;
                let s = be_u16_at(raw, p)?;
                let e = be_u16_at(raw, p + 2)?;
                if gid < s {
                    hi = mid;
                } else if gid > e {
                    lo = mid + 1;
                } else {
                    let start_cov = be_u16_at(raw, p + 4)?;
                    return Some(start_cov.wrapping_add(gid - s));
                }
            }
            None
        }
        _ => None,
    }
}

#[inline]
fn class_of(raw: &[u8], off: usize, gid: u16) -> u16 {
    let Some(fmt) = be_u16_at(raw, off) else {
        return 0;
    };
    match fmt {
        1 => {
            let Some(start_gid) = be_u16_at(raw, off + 2) else {
                return 0;
            };
            let Some(cnt) = be_u16_at(raw, off + 4) else {
                return 0;
            };
            if gid < start_gid || (gid - start_gid) >= cnt {
                return 0;
            }
            be_u16_at(raw, off + 6 + ((gid - start_gid) as usize) * 2).unwrap_or(0)
        }
        2 => {
            let Some(cnt) = be_u16_at(raw, off + 2) else {
                return 0;
            };
            let cnt = cnt as usize;
            let base = off + 4;
            if base
                .checked_add(cnt.saturating_mul(6))
                .is_none_or(|e| e > raw.len())
            {
                return 0;
            }
            let mut lo = 0usize;
            let mut hi = cnt;
            while lo < hi {
                let mid = (lo + hi) / 2;
                let p = base + mid * 6;
                let s = be_u16_at(raw, p).unwrap_or(0);
                let e = be_u16_at(raw, p + 2).unwrap_or(0);
                if gid < s {
                    hi = mid;
                } else if gid > e {
                    lo = mid + 1;
                } else {
                    return be_u16_at(raw, p + 4).unwrap_or(0);
                }
            }
            0
        }
        _ => 0,
    }
}
