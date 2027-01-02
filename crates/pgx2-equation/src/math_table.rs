#![forbid(unsafe_code)]

//! OpenType `MATH` table `MathConstants` parser, pluggable `MathFontMetrics` hook,
//! and calibrated fallback em-width tables for `pgx2-equation`.

use crate::latex_parser::EquationError;
use pgx2_contracts::SecurityBudget;

const MATH_HEADER_LEN: usize = 10;
const MATH_CONSTANTS_LEN: usize = 214;

/// Normalized OpenType `MATH` table `MathConstants` in em units.
#[derive(Debug, Clone, Copy, PartialEq)]
#[doc(hidden)]
pub struct MathTableConstants {
    /// Script size scale factor (`scriptPercentScaleDown / 100.0`).
    pub script_percent_scale_down: f32,
    /// Script-script size scale factor (`scriptScriptPercentScaleDown / 100.0`).
    pub script_script_percent_scale_down: f32,
    /// Height of the math axis above the baseline in ems.
    pub axis_height_em: f32,
    /// Minimum height of display-style large operators in ems.
    pub display_operator_min_height_em: f32,
    /// Default thickness of fraction rules in ems.
    pub fraction_rule_thickness_em: f32,
    /// Minimum shift up of fraction numerator in text style (ems).
    pub fraction_numerator_shift_up_em: f32,
    /// Minimum shift up of fraction numerator in display style (ems).
    pub fraction_numerator_display_style_shift_up_em: f32,
    /// Minimum shift down of fraction denominator in text style (ems).
    pub fraction_denominator_shift_down_em: f32,
    /// Minimum shift down of fraction denominator in display style (ems).
    pub fraction_denominator_display_style_shift_down_em: f32,
    /// Minimum clearance between numerator and fraction bar in text style (ems).
    pub fraction_numerator_gap_min_em: f32,
    /// Minimum clearance between numerator and fraction bar in display style (ems).
    pub fraction_num_display_style_gap_min_em: f32,
    /// Minimum clearance between denominator and fraction bar in text style (ems).
    pub fraction_denominator_gap_min_em: f32,
    /// Minimum clearance between denominator and fraction bar in display style (ems).
    pub fraction_denom_display_style_gap_min_em: f32,
    /// Horizontal gap between numerator and denominator in bevelled fractions (ems).
    pub skewed_fraction_horizontal_gap_em: f32,
    /// Vertical gap between numerator and denominator in bevelled fractions (ems).
    pub skewed_fraction_vertical_gap_em: f32,
    /// Vertical gap between base and overbar (ems).
    pub overbar_vertical_gap_em: f32,
    /// Vertical gap between base and underbar (ems).
    pub underbar_vertical_gap_em: f32,
    /// Vertical gap between radicand and radical bar in non-display style (ems).
    pub radical_vertical_gap_em: f32,
    /// Vertical gap between radicand and radical bar in display style (ems).
    pub radical_display_style_vertical_gap_em: f32,
    /// Thickness of the radical vinculum rule (ems).
    pub radical_rule_thickness_em: f32,
    /// Extra ascender clearance above the radical vinculum (ems).
    pub radical_extra_ascender_em: f32,
    /// Horizontal kern inserted before the radical degree (ems).
    pub radical_kern_before_degree_em: f32,
    /// Horizontal kern inserted after the radical degree (typically negative, ems).
    pub radical_kern_after_degree_em: f32,
    /// Fraction of total radical height from bottom to degree baseline (`0.0..=1.0`).
    pub radical_degree_bottom_raise_percent: f32,
    /// Standard superscript baseline shift up (ems).
    pub superscript_shift_up_em: f32,
    /// Cramped superscript baseline shift up (ems).
    pub superscript_shift_up_cramped_em: f32,
    /// Standard subscript baseline shift down (ems).
    pub subscript_shift_down_em: f32,
    /// Minimum clearance between superscript and subscript boxes (ems).
    pub sub_superscript_gap_min_em: f32,
    /// Minimum clearance above an operator for upper limits (ems).
    pub upper_limit_gap_min_em: f32,
    /// Minimum clearance below an operator for lower limits (ems).
    pub lower_limit_gap_min_em: f32,
    /// Minimum clearance between stacked numerator and denominator without bar (ems).
    pub stack_gap_min_em: f32,
}

impl Default for MathTableConstants {
    fn default() -> Self {
        Self {
            script_percent_scale_down: 0.71,
            script_script_percent_scale_down: 0.52,
            axis_height_em: 0.25,
            display_operator_min_height_em: 1.55,
            fraction_rule_thickness_em: 0.064,
            fraction_numerator_shift_up_em: 0.56,
            fraction_numerator_display_style_shift_up_em: 0.56,
            fraction_denominator_shift_down_em: 0.48,
            fraction_denominator_display_style_shift_down_em: 0.48,
            fraction_numerator_gap_min_em: 0.08,
            fraction_num_display_style_gap_min_em: 0.10,
            fraction_denominator_gap_min_em: 0.08,
            fraction_denom_display_style_gap_min_em: 0.10,
            skewed_fraction_horizontal_gap_em: 0.22,
            skewed_fraction_vertical_gap_em: 0.10,
            overbar_vertical_gap_em: 0.12,
            underbar_vertical_gap_em: 0.11,
            radical_vertical_gap_em: 0.135,
            radical_display_style_vertical_gap_em: 0.145,
            radical_rule_thickness_em: 0.064,
            radical_extra_ascender_em: 0.045,
            radical_kern_before_degree_em: 0.10,
            radical_kern_after_degree_em: -0.35,
            radical_degree_bottom_raise_percent: 0.55,
            superscript_shift_up_em: 0.42,
            superscript_shift_up_cramped_em: 0.34,
            subscript_shift_down_em: 0.22,
            sub_superscript_gap_min_em: 0.24,
            upper_limit_gap_min_em: 0.14,
            lower_limit_gap_min_em: 0.14,
            stack_gap_min_em: 0.14,
        }
    }
}

#[inline]
fn read_be_u16(bytes: &[u8], offset: usize) -> Result<u16, EquationError> {
    let slice = bytes
        .get(offset..offset + 2)
        .ok_or_else(|| EquationError::Syntax {
            offset,
            message: "truncated OpenType MATH u16 field".to_string(),
        })?;
    Ok(u16::from_be_bytes([slice[0], slice[1]]))
}

#[inline]
fn read_be_i16(bytes: &[u8], offset: usize) -> Result<i16, EquationError> {
    let slice = bytes
        .get(offset..offset + 2)
        .ok_or_else(|| EquationError::Syntax {
            offset,
            message: "truncated OpenType MATH i16 field".to_string(),
        })?;
    Ok(i16::from_be_bytes([slice[0], slice[1]]))
}

#[inline]
fn read_math_value_record_em(
    bytes: &[u8],
    constants_offset: usize,
    record_index: usize,
    inv_upem: f32,
) -> Result<f32, EquationError> {
    let rec_off = constants_offset + 8 + record_index * 4;
    let raw_val = read_be_i16(bytes, rec_off)?;
    let device_offset = read_be_u16(bytes, rec_off + 2)? as usize;
    if device_offset != 0 {
        let target = constants_offset.saturating_add(device_offset);
        if target > bytes.len() {
            return Err(EquationError::Syntax {
                offset: rec_off + 2,
                message: "OpenType MATH MathValueRecord deviceOffset exceeds table bounds"
                    .to_string(),
            });
        }
    }
    Ok((raw_val as f32) * inv_upem)
}

impl MathTableConstants {
    /// Parses an OpenType `MATH` SFNT table into normalized `MathTableConstants`,
    /// bounded by `SecurityBudget` and failing closed on truncated or malformed input.
    pub fn parse_sfnt_math_table(
        table_bytes: &[u8],
        upem: u16,
        budget: &SecurityBudget,
    ) -> Result<Self, EquationError> {
        budget.validate()?;
        budget.check_entry_bytes(table_bytes.len())?;

        if upem == 0 {
            return Err(EquationError::Syntax {
                offset: 0,
                message: "OpenType MATH table requires non-zero unitsPerEm".to_string(),
            });
        }
        if table_bytes.len() < MATH_HEADER_LEN {
            return Err(EquationError::Syntax {
                offset: 0,
                message: "truncated OpenType MATH table header".to_string(),
            });
        }

        let major_version = read_be_u16(table_bytes, 0)?;
        let _minor_version = read_be_u16(table_bytes, 2)?;
        if major_version != 1 {
            return Err(EquationError::Syntax {
                offset: 0,
                message: format!("unsupported OpenType MATH majorVersion {}", major_version),
            });
        }

        let constants_offset = read_be_u16(table_bytes, 4)? as usize;
        let glyph_info_offset = read_be_u16(table_bytes, 6)? as usize;
        let variants_offset = read_be_u16(table_bytes, 8)? as usize;

        if constants_offset < MATH_HEADER_LEN
            || constants_offset.saturating_add(MATH_CONSTANTS_LEN) > table_bytes.len()
        {
            return Err(EquationError::Syntax {
                offset: 4,
                message: "OpenType MATH MathConstants subtable out of bounds or truncated"
                    .to_string(),
            });
        }
        if glyph_info_offset > table_bytes.len() {
            return Err(EquationError::Syntax {
                offset: 6,
                message: "OpenType MATH mathGlyphInfoOffset exceeds table length".to_string(),
            });
        }
        if variants_offset > table_bytes.len() {
            return Err(EquationError::Syntax {
                offset: 8,
                message: "OpenType MATH mathVariantsOffset exceeds table length".to_string(),
            });
        }

        let script_pct = read_be_i16(table_bytes, constants_offset)?;
        let script_script_pct = read_be_i16(table_bytes, constants_offset + 2)?;
        if !(1..=100).contains(&script_pct) || !(1..=100).contains(&script_script_pct) {
            return Err(EquationError::Syntax {
                offset: constants_offset,
                message: "OpenType MATH script scale percent out of valid 1..=100 range"
                    .to_string(),
            });
        }

        let _delim_min_h = read_be_u16(table_bytes, constants_offset + 4)?;
        let disp_op_min_h = read_be_u16(table_bytes, constants_offset + 6)?;
        let rad_deg_raise_pct = read_be_i16(table_bytes, constants_offset + 212)?;
        if !(0..=100).contains(&rad_deg_raise_pct) {
            return Err(EquationError::Syntax {
                offset: constants_offset + 212,
                message: "OpenType MATH radicalDegreeBottomRaisePercent out of valid 0..=100 range"
                    .to_string(),
            });
        }

        let inv_upem = 1.0f32 / (upem as f32);
        let rec =
            |idx: usize| read_math_value_record_em(table_bytes, constants_offset, idx, inv_upem);

        let display_op_em = if disp_op_min_h == 0 {
            1.55
        } else {
            ((disp_op_min_h as f32) * inv_upem).clamp(0.8, 4.0)
        };

        Ok(Self {
            script_percent_scale_down: (script_pct as f32) / 100.0,
            script_script_percent_scale_down: (script_script_pct as f32) / 100.0,
            axis_height_em: rec(1)?.clamp(0.0, 1.0),
            display_operator_min_height_em: display_op_em,
            subscript_shift_down_em: rec(4)?.clamp(0.0, 1.5),
            superscript_shift_up_em: rec(7)?.clamp(0.0, 1.5),
            superscript_shift_up_cramped_em: rec(8)?.clamp(0.0, 1.5),
            sub_superscript_gap_min_em: rec(11)?.clamp(0.0, 1.0),
            upper_limit_gap_min_em: rec(14)?.clamp(0.0, 1.0),
            lower_limit_gap_min_em: rec(16)?.clamp(0.0, 1.0),
            stack_gap_min_em: rec(22)?.clamp(0.0, 1.5),
            fraction_numerator_shift_up_em: rec(28)?.clamp(0.0, 2.0),
            fraction_numerator_display_style_shift_up_em: rec(29)?.clamp(0.0, 2.5),
            fraction_denominator_shift_down_em: rec(30)?.clamp(0.0, 2.0),
            fraction_denominator_display_style_shift_down_em: rec(31)?.clamp(0.0, 2.5),
            fraction_numerator_gap_min_em: rec(32)?.clamp(0.0, 1.0),
            fraction_num_display_style_gap_min_em: rec(33)?.clamp(0.0, 1.0),
            fraction_rule_thickness_em: rec(34)?.clamp(0.01, 0.35),
            fraction_denominator_gap_min_em: rec(35)?.clamp(0.0, 1.0),
            fraction_denom_display_style_gap_min_em: rec(36)?.clamp(0.0, 1.0),
            skewed_fraction_horizontal_gap_em: rec(37)?.clamp(0.0, 1.5),
            skewed_fraction_vertical_gap_em: rec(38)?.clamp(0.0, 1.5),
            overbar_vertical_gap_em: rec(39)?.clamp(0.0, 1.0),
            underbar_vertical_gap_em: rec(42)?.clamp(0.0, 1.0),
            radical_vertical_gap_em: rec(45)?.clamp(0.0, 1.0),
            radical_display_style_vertical_gap_em: rec(46)?.clamp(0.0, 1.0),
            radical_rule_thickness_em: rec(47)?.clamp(0.01, 0.35),
            radical_extra_ascender_em: rec(48)?.clamp(0.0, 0.5),
            radical_kern_before_degree_em: rec(49)?.clamp(-0.5, 1.0),
            radical_kern_after_degree_em: rec(50)?.clamp(-1.5, 1.0),
            radical_degree_bottom_raise_percent: (rad_deg_raise_pct as f32) / 100.0,
        })
    }
}

/// Font metrics provider hook for injecting real SFNT `hmtx` glyph advances and
/// parsed OpenType `MATH` table constants into `pgx2-equation` without circular crate dependencies.
#[doc(hidden)]
pub trait MathFontMetrics {
    /// Returns the OpenType `MATH` table constants for the active math font.
    fn math_constants(&self) -> MathTableConstants {
        MathTableConstants::default()
    }

    /// Returns the horizontal advance width of `ch` in em units (`advance_width / units_per_em`),
    /// or `None` to fall back to the built-in calibrated math metric table.
    fn glyph_advance_em(&self, ch: char, italic: bool, bold: bool) -> Option<f32> {
        let _ = (ch, italic, bold);
        None
    }
}

/// Default built-in `MathFontMetrics` implementation backed by `MathTableConstants`
/// and the calibrated per-glyph fallback advance table.
#[derive(Debug, Clone, Copy, Default)]
#[doc(hidden)]
pub struct FallbackMathFontMetrics {
    constants: MathTableConstants,
}

impl FallbackMathFontMetrics {
    /// Creates a fallback metrics provider with custom `MathTableConstants`.
    pub const fn new(constants: MathTableConstants) -> Self {
        Self { constants }
    }
}

impl MathFontMetrics for FallbackMathFontMetrics {
    fn math_constants(&self) -> MathTableConstants {
        self.constants
    }
}

const ASCII_ADVANCE_MILLI_EM: [u16; 95] = [
    260, 330, 410, 520, 520, 820, 760, 260, 330, 330, 520, 660, 280, 600, 280, 310, 520, 520, 520,
    520, 520, 520, 520, 520, 520, 520, 290, 290, 660, 660, 660, 460, 880, 660, 640, 640, 670, 610,
    580, 670, 680, 310, 410, 660, 590, 800, 670, 670, 590, 670, 650, 570, 610, 670, 660, 820, 660,
    650, 600, 330, 310, 330, 480, 520, 330, 480, 510, 460, 510, 470, 320, 500, 510, 290, 290, 500,
    290, 770, 510, 500, 510, 510, 390, 420, 310, 510, 490, 740, 500, 500, 460, 460, 310, 460, 540,
];

#[inline]
pub(crate) fn fallback_char_advance_em(ch: char, italic: bool, bold: bool, monospace: bool) -> f32 {
    if monospace {
        return 0.60;
    }
    let base = if (' '..='~').contains(&ch) {
        let mut adv = (ASCII_ADVANCE_MILLI_EM[(ch as usize) - 0x20] as f32) * 0.001;
        if italic {
            match ch {
                'f' => adv = 0.35,
                'j' => adv = 0.31,
                'v' | 'w' | 'y' => adv *= 0.98,
                _ => {}
            }
        }
        adv
    } else {
        match ch {
            '′' | '″' | '‴' => 0.29,
            '−' | '–' => 0.60,
            '—' => 0.92,
            '±' | '∓' | '×' | '÷' | '≤' | '≥' | '⩽' | '⩾' | '≠' | '≈' | '≡' | '≅' | '∼' | '≃'
            | '∝' | '∈' | '∉' | '∋' | '⊂' | '⊃' | '⊆' | '⊇' | '⊕' | '⊖' | '⊗' | '⊘' | '⊙' | '∪'
            | '∩' | '⊔' | '⊓' | '∨' | '∧' | '⊢' | '⊨' | '⊥' | '≪' | '≫' => 0.66,
            '·' | '•' => 0.30,
            '∘' | '∗' | '⋆' | '∖' | '≀' | '†' | '‡' => 0.50,
            '∣' | '∥' => 0.33,
            '∞' => 0.72,
            '∂' => 0.52,
            '∇' => 0.68,
            '∀' => 0.62,
            '∃' | '∄' => 0.55,
            '∅' => 0.60,
            '¬' => 0.64,
            'ℏ' => 0.54,
            'ℓ' => 0.42,
            '∠' | '△' => 0.68,
            '…' | '⋯' => 0.88,
            '⋮' => 0.30,
            '⋱' => 0.85,
            '→' | '←' | '↔' | '⇒' | '⇐' | '⇔' | '↦' | '↪' => 0.76,
            '↑' | '↓' => 0.50,
            '⟶' | '⟵' | '⟹' | '⟺' => 1.05,
            '⟨' | '⟩' | '⌊' | '⌋' | '⌈' | '⌉' => 0.36,
            '‖' => 0.42,
            'α' => 0.51,
            'β' => 0.51,
            'γ' => 0.49,
            'δ' => 0.48,
            'ε' | 'ϵ' => 0.46,
            'ζ' => 0.45,
            'η' => 0.51,
            'θ' | 'ϑ' => 0.49,
            'ι' => 0.31,
            'κ' => 0.51,
            'λ' => 0.52,
            'μ' => 0.52,
            'ν' => 0.47,
            'ξ' => 0.46,
            'ο' => 0.49,
            'π' | 'ϖ' => 0.53,
            'ρ' | 'ϱ' => 0.49,
            'σ' | 'ς' => 0.52,
            'τ' => 0.44,
            'υ' => 0.49,
            'φ' | 'ϕ' => 0.53,
            'χ' => 0.51,
            'ψ' => 0.57,
            'ω' => 0.59,
            'Γ' => 0.59,
            'Δ' => 0.66,
            'Θ' => 0.68,
            'Λ' => 0.65,
            'Ξ' => 0.62,
            'Π' => 0.70,
            'Σ' => 0.63,
            'Υ' => 0.66,
            'Φ' => 0.70,
            'Ψ' => 0.72,
            'Ω' => 0.70,
            '∑' | '∏' | '∐' | '⋃' | '⋂' | '⨁' | '⨂' | '⨆' | '⋁' | '⋀' => 0.88,
            '∫' => 0.35,
            '∬' => 0.60,
            '∭' => 0.85,
            '∮' => 0.40,
            'ℂ' | 'ℍ' | 'ℕ' | 'ℙ' | 'ℚ' | 'ℝ' | 'ℤ' | 'ℬ' | 'ℰ' | 'ℱ' | 'ℋ' | 'ℐ' | 'ℒ' | 'ℳ'
            | 'ℛ' | 'ℭ' | 'ℌ' | 'ℑ' | 'ℜ' | 'ℨ' | 'ℵ' | '℘' => 0.66,
            '\u{1D400}'..='\u{1D7FF}' => 0.62,
            '\u{AC00}'..='\u{D7AF}' | '\u{4E00}'..='\u{9FFF}' | '\u{3040}'..='\u{30FF}' => 1.00,
            _ => 0.54,
        }
    };
    if bold {
        base * 1.06
    } else {
        base
    }
}
