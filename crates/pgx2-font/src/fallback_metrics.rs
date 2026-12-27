#![forbid(unsafe_code)]

//! Procedural fallback glyph metrics and proportional design-unit outlines for CJK,
//! Hiragana, Katakana, and Hangul when no system CJK font is available.

use crate::outline::{DesignGlyphOutline, DesignOutlineCmd, DesignPoint};
use crate::registry::FallbackScriptGroup;
use pgx2_contracts::Q26Pt;

/// Normalized 1000-UPEM fallback glyph advance and proportion metrics.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FallbackGlyphMetrics {
    pub script_group: FallbackScriptGroup,
    pub advance_units_1000: u16,
    pub ascender_units_1000: i16,
    pub descender_units_1000: i16,
    pub stroke_width_units_1000: u16,
    pub is_fullwidth: bool,
}

impl FallbackGlyphMetrics {
    /// Converts the fallback advance width into `Q26Pt` at the requested `font_size`.
    #[inline]
    pub const fn advance_q26(self, font_size: Q26Pt) -> Q26Pt {
        let num = (self.advance_units_1000 as i64) * (font_size.0 as i64);
        Q26Pt(((num + 500) / 1000) as i32)
    }
}

/// Computes typographic fallback metrics in 1000-UPEM design units for `ch`.
#[doc(hidden)]
pub const fn fallback_glyph_metrics(ch: char) -> FallbackGlyphMetrics {
    let code = ch as u32;
    let group = FallbackScriptGroup::classify_char(ch);
    match group {
        FallbackScriptGroup::KoreanHangul => FallbackGlyphMetrics {
            script_group: group,
            advance_units_1000: 868,
            ascender_units_1000: 880,
            descender_units_1000: -120,
            stroke_width_units_1000: 88,
            is_fullwidth: true,
        },
        FallbackScriptGroup::JapaneseKana => {
            let small_kana = matches!(
                code,
                0x3041
                    | 0x3043
                    | 0x3045
                    | 0x3047
                    | 0x3049
                    | 0x3063
                    | 0x3083
                    | 0x3085
                    | 0x3087
                    | 0x308E
                    | 0x30A1
                    | 0x30A3
                    | 0x30A5
                    | 0x30A7
                    | 0x30A9
                    | 0x30C3
                    | 0x30E3
                    | 0x30E5
                    | 0x30E7
                    | 0x30EE
            );
            FallbackGlyphMetrics {
                script_group: group,
                advance_units_1000: if small_kana { 760 } else { 860 },
                ascender_units_1000: 880,
                descender_units_1000: -120,
                stroke_width_units_1000: 78,
                is_fullwidth: true,
            }
        }
        FallbackScriptGroup::CjkIdeograph => FallbackGlyphMetrics {
            script_group: group,
            advance_units_1000: 880,
            ascender_units_1000: 880,
            descender_units_1000: -120,
            stroke_width_units_1000: 78,
            is_fullwidth: true,
        },
        FallbackScriptGroup::SymbolsEmoji => {
            let wide = code >= 0x1F000 || matches!(code, 0x3000..=0x303F);
            FallbackGlyphMetrics {
                script_group: group,
                advance_units_1000: if wide { 1000 } else { 620 },
                ascender_units_1000: 860,
                descender_units_1000: -140,
                stroke_width_units_1000: 64,
                is_fullwidth: wide,
            }
        }
        _ => {
            let is_cjk_punct = matches!(
                code,
                0x3000..=0x303F | 0xFF01..=0xFF60 | 0xFE30..=0xFE4F
            );
            FallbackGlyphMetrics {
                script_group: group,
                advance_units_1000: if is_cjk_punct { 860 } else { 560 },
                ascender_units_1000: 800,
                descender_units_1000: -200,
                stroke_width_units_1000: 68,
                is_fullwidth: is_cjk_punct,
            }
        }
    }
}

/// Synthesizes a filled 1000-UPEM vector outline for Hangul, Hiragana, Katakana,
/// and CJK Ideograph fallback rendering so missing CJK fonts never emit hollow tofu boxes.
#[doc(hidden)]
pub fn synthesize_fallback_design_outline(ch: char) -> Option<DesignGlyphOutline> {
    let code = ch as u32;
    let metrics = fallback_glyph_metrics(ch);
    let mut b = StrokeBuilder::new(metrics.stroke_width_units_1000 as i32);

    if (0xAC00..=0xD7A3).contains(&code) {
        let syl = code - 0xAC00;
        let cho = (syl / 588) as u8;
        let jung = ((syl % 588) / 28) as u8;
        let jong = (syl % 28) as u8;
        emit_hangul_syllable(&mut b, cho, jung, jong);
        return Some(b.finish());
    }
    if (0x3131..=0x314E).contains(&code) {
        let idx = ((code - 0x3131) % 19) as u8;
        emit_hangul_consonant(&mut b, idx, 140, 780, 80, 760);
        return Some(b.finish());
    }
    if (0x314F..=0x3163).contains(&code) {
        let idx = ((code - 0x314F) % 21) as u8;
        emit_hangul_vowel(&mut b, idx, 160, 760, 60, 780);
        return Some(b.finish());
    }
    if (0x3041..=0x3096).contains(&code) || (0x309D..=0x309F).contains(&code) {
        emit_hiragana(&mut b, code);
        return Some(b.finish());
    }
    if (0x30A1..=0x30FA).contains(&code) || (0x30FC..=0x30FF).contains(&code) {
        emit_katakana(&mut b, code);
        return Some(b.finish());
    }
    if (0x3400..=0x4DBF).contains(&code) || (0x4E00..=0x9FFF).contains(&code) {
        emit_cjk_ideograph(&mut b, code);
        return Some(b.finish());
    }
    None
}

struct StrokeBuilder {
    half_w: i32,
    contours: u16,
    cmds: Vec<DesignOutlineCmd>,
}

impl StrokeBuilder {
    fn new(stroke_width: i32) -> Self {
        Self {
            half_w: (stroke_width / 2).max(16),
            contours: 0,
            cmds: Vec::with_capacity(48),
        }
    }

    fn stroke(&mut self, x0: i32, y0: i32, x1: i32, y1: i32) {
        let y0 = y0 - 48;
        let y1 = y1 - 48;
        let dx = (x1 - x0) as f32;
        let dy = (y1 - y0) as f32;
        let len = (dx * dx + dy * dy).sqrt();
        if len < 1.0 {
            self.dot(x0, y0, self.half_w);
            return;
        }
        let hw = self.half_w as f32;
        let nx = (-dy / len) * hw;
        let ny = (dx / len) * hw;
        let p0 = DesignPoint::new(
            (x0 as f32 + nx).round() as i32,
            (y0 as f32 + ny).round() as i32,
        );
        let p1 = DesignPoint::new(
            (x1 as f32 + nx).round() as i32,
            (y1 as f32 + ny).round() as i32,
        );
        let p2 = DesignPoint::new(
            (x1 as f32 - nx).round() as i32,
            (y1 as f32 - ny).round() as i32,
        );
        let p3 = DesignPoint::new(
            (x0 as f32 - nx).round() as i32,
            (y0 as f32 - ny).round() as i32,
        );
        self.cmds.push(DesignOutlineCmd::MoveTo(p0));
        self.cmds.push(DesignOutlineCmd::LineTo(p1));
        self.cmds.push(DesignOutlineCmd::LineTo(p2));
        self.cmds.push(DesignOutlineCmd::LineTo(p3));
        self.cmds.push(DesignOutlineCmd::Close);
        self.contours = self.contours.saturating_add(1);
    }

    fn polyline(&mut self, pts: &[(i32, i32)]) {
        for pair in pts.windows(2) {
            self.stroke(pair[0].0, pair[0].1, pair[1].0, pair[1].1);
        }
    }

    fn ring(&mut self, cx: i32, cy: i32, rx: i32, ry: i32) {
        const SEGS: usize = 12;
        let mut pts = [(0i32, 0i32); SEGS + 1];
        for (i, slot) in pts.iter_mut().enumerate() {
            let ang = (i as f32) * core::f32::consts::TAU / (SEGS as f32);
            *slot = (
                cx + ((rx as f32) * ang.cos()).round() as i32,
                cy + ((ry as f32) * ang.sin()).round() as i32,
            );
        }
        self.polyline(&pts);
    }

    fn dot(&mut self, cx: i32, cy: i32, r: i32) {
        let cy = cy - 48;
        let rad = r.max(18);
        self.cmds.push(DesignOutlineCmd::MoveTo(DesignPoint::new(
            cx - rad,
            cy - rad,
        )));
        self.cmds.push(DesignOutlineCmd::LineTo(DesignPoint::new(
            cx + rad,
            cy - rad,
        )));
        self.cmds.push(DesignOutlineCmd::LineTo(DesignPoint::new(
            cx + rad,
            cy + rad,
        )));
        self.cmds.push(DesignOutlineCmd::LineTo(DesignPoint::new(
            cx - rad,
            cy + rad,
        )));
        self.cmds.push(DesignOutlineCmd::Close);
        self.contours = self.contours.saturating_add(1);
    }

    fn dakuten(&mut self) {
        self.stroke(760, 740, 825, 675);
        self.stroke(845, 740, 910, 675);
    }

    fn handakuten(&mut self) {
        self.ring(835, 710, 58, 58);
    }

    fn finish(self) -> DesignGlyphOutline {
        let mut out = DesignGlyphOutline {
            glyph_id: 0,
            contour_count: self.contours,
            is_compound: false,
            min_x: 0,
            min_y: 0,
            max_x: 0,
            max_y: 0,
            commands: self.cmds,
        };
        out.recompute_control_bounds();
        out
    }
}

fn emit_hangul_syllable(b: &mut StrokeBuilder, cho: u8, jung: u8, jong: u8) {
    let has_jong = jong != 0;
    let is_horiz_vowel = matches!(jung, 8 | 12 | 13 | 17 | 18);
    let is_mixed_vowel = matches!(jung, 9 | 10 | 11 | 14 | 15 | 16 | 19);
    let body_bot = if has_jong { 300 } else { 70 };

    if is_horiz_vowel {
        let cho_bot = body_bot + ((780 - body_bot) * 44) / 100;
        emit_hangul_consonant(b, cho, 150, 770, cho_bot, 780);
        emit_hangul_vowel(b, jung, 110, 810, body_bot, cho_bot - 30);
    } else if is_mixed_vowel {
        let cho_bot = body_bot + ((780 - body_bot) * 48) / 100;
        emit_hangul_consonant(b, cho, 110, 560, cho_bot, 780);
        emit_hangul_vowel(b, jung, 100, 820, body_bot, 780);
    } else {
        emit_hangul_consonant(b, cho, 95, 520, body_bot + 40, 770);
        emit_hangul_vowel(b, jung, 560, 825, body_bot, 790);
    }

    if has_jong {
        let j_cho = jongseong_to_choseong_shape(jong);
        emit_hangul_consonant(b, j_cho, 165, 755, 25, 255);
    }
}

const fn jongseong_to_choseong_shape(jong: u8) -> u8 {
    match jong {
        1..=3 => 0,
        4..=6 => 2,
        7 => 3,
        8..=15 => 5,
        16 => 6,
        17 | 18 => 7,
        19 | 20 => 9,
        21 => 11,
        22 => 12,
        23 => 14,
        24 => 15,
        25 => 16,
        26 => 17,
        _ => 18,
    }
}

fn emit_hangul_consonant(b: &mut StrokeBuilder, idx: u8, x0: i32, x1: i32, y0: i32, y1: i32) {
    let xm = (x0 + x1) / 2;
    let ym = (y0 + y1) / 2;
    let w = (x1 - x0).max(40);
    let h = (y1 - y0).max(40);
    match idx {
        0 => {
            b.stroke(x0, y1, x1, y1);
            b.stroke(x1, y1, x1, y0);
        }
        1 => {
            b.stroke(x0, y1, xm - 15, y1);
            b.stroke(xm - 15, y1, xm - 15, y0);
            b.stroke(xm + 15, y1, x1, y1);
            b.stroke(x1, y1, x1, y0);
        }
        2 => {
            b.stroke(x0, y1, x0, y0);
            b.stroke(x0, y0, x1, y0);
        }
        3 | 4 => {
            b.stroke(x0, y1, x1, y1);
            b.stroke(x0, y1, x0, y0);
            b.stroke(x0, y0, x1, y0);
            if idx == 4 {
                b.stroke(x0 + w / 3, y1, x0 + w / 3, y0);
            }
        }
        5 => {
            b.stroke(x0, y1, x1, y1);
            b.stroke(x1, y1, x1, ym);
            b.stroke(x0, ym, x1, ym);
            b.stroke(x0, ym, x0, y0);
            b.stroke(x0, y0, x1, y0);
        }
        6 => {
            b.stroke(x0, y1, x1, y1);
            b.stroke(x1, y1, x1, y0);
            b.stroke(x1, y0, x0, y0);
            b.stroke(x0, y0, x0, y1);
        }
        7 | 8 => {
            b.stroke(x0, y1, x0, y0);
            b.stroke(x1, y1, x1, y0);
            b.stroke(x0, ym, x1, ym);
            b.stroke(x0, y0, x1, y0);
            if idx == 8 {
                b.stroke(xm, y1, xm, y0);
            }
        }
        9 | 10 => {
            b.stroke(xm, y1, x0, y0);
            b.stroke(xm, y1 - h / 4, x1, y0);
            if idx == 10 {
                b.stroke(xm + w / 5, y1, x1, y0);
            }
        }
        11 => b.ring(xm, ym, (w * 42) / 100, (h * 42) / 100),
        12 | 13 => {
            b.stroke(x0, y1, x1, y1);
            b.stroke(xm, y1, x0, y0);
            b.stroke(xm, ym, x1, y0);
            if idx == 13 {
                b.stroke(xm + w / 5, y1, x1, y0);
            }
        }
        14 => {
            b.stroke(xm - w / 5, y1, xm + w / 5, y1);
            b.stroke(x0, y1 - h / 5, x1, y1 - h / 5);
            b.stroke(xm, y1 - h / 5, x0, y0);
            b.stroke(xm, ym, x1, y0);
        }
        15 => {
            b.stroke(x0, y1, x1, y1);
            b.stroke(x1, y1, x1, y0);
            b.stroke(x0, ym, x1, ym);
        }
        16 => {
            b.stroke(x0, y1, x1, y1);
            b.stroke(x0, ym, x1, ym);
            b.stroke(x0, y0, x1, y0);
            b.stroke(x0, y1, x0, y0);
        }
        17 => {
            b.stroke(x0, y1, x1, y1);
            b.stroke(x0, y0, x1, y0);
            b.stroke(x0 + w / 4, y1, x0 + w / 4, y0);
            b.stroke(x1 - w / 4, y1, x1 - w / 4, y0);
        }
        _ => {
            b.stroke(xm - w / 5, y1, xm + w / 5, y1);
            b.stroke(x0, y1 - h / 5, x1, y1 - h / 5);
            b.ring(xm, y0 + (h * 34) / 100, (w * 34) / 100, (h * 30) / 100);
        }
    }
}

fn emit_hangul_vowel(b: &mut StrokeBuilder, idx: u8, x0: i32, x1: i32, y0: i32, y1: i32) {
    let xm = (x0 + x1) / 2;
    let ym = (y0 + y1) / 2;
    let w = (x1 - x0).max(40);
    let h = (y1 - y0).max(40);
    let v_x = x0 + (w * 45) / 100;
    match idx {
        0 => {
            b.stroke(v_x, y1, v_x, y0);
            b.stroke(v_x, ym, x1, ym);
        }
        1 => {
            b.stroke(v_x - 30, y1, v_x - 30, y0);
            b.stroke(x1, y1, x1, y0);
            b.stroke(v_x - 30, ym, x1, ym);
        }
        2 => {
            b.stroke(v_x, y1, v_x, y0);
            b.stroke(v_x, ym + h / 7, x1, ym + h / 7);
            b.stroke(v_x, ym - h / 7, x1, ym - h / 7);
        }
        3 => {
            b.stroke(v_x - 30, y1, v_x - 30, y0);
            b.stroke(x1, y1, x1, y0);
            b.stroke(v_x - 30, ym + h / 7, x1, ym + h / 7);
            b.stroke(v_x - 30, ym - h / 7, x1, ym - h / 7);
        }
        4 => {
            b.stroke(x1 - 30, y1, x1 - 30, y0);
            b.stroke(x0, ym, x1 - 30, ym);
        }
        5 => {
            b.stroke(v_x, y1, v_x, y0);
            b.stroke(x1, y1, x1, y0);
            b.stroke(x0, ym, v_x, ym);
        }
        6 => {
            b.stroke(x1 - 30, y1, x1 - 30, y0);
            b.stroke(x0, ym + h / 7, x1 - 30, ym + h / 7);
            b.stroke(x0, ym - h / 7, x1 - 30, ym - h / 7);
        }
        7 => {
            b.stroke(v_x, y1, v_x, y0);
            b.stroke(x1, y1, x1, y0);
            b.stroke(x0, ym + h / 7, v_x, ym + h / 7);
            b.stroke(x0, ym - h / 7, v_x, ym - h / 7);
        }
        8 => {
            b.stroke(x0, y0 + h / 3, x1, y0 + h / 3);
            b.stroke(xm, y0 + h / 3, xm, y1);
        }
        12 => {
            b.stroke(x0, y0 + h / 3, x1, y0 + h / 3);
            b.stroke(xm - w / 7, y0 + h / 3, xm - w / 7, y1);
            b.stroke(xm + w / 7, y0 + h / 3, xm + w / 7, y1);
        }
        13 => {
            b.stroke(x0, y1 - h / 3, x1, y1 - h / 3);
            b.stroke(xm, y1 - h / 3, xm, y0);
        }
        17 => {
            b.stroke(x0, y1 - h / 3, x1, y1 - h / 3);
            b.stroke(xm - w / 7, y1 - h / 3, xm - w / 7, y0);
            b.stroke(xm + w / 7, y1 - h / 3, xm + w / 7, y0);
        }
        18 => {
            b.stroke(x0, ym, x1, ym);
        }
        9..=11 => {
            b.stroke(x0, y0 + h / 5, x1 - w / 4, y0 + h / 5);
            b.stroke(x0 + w / 3, y0 + h / 5, x0 + w / 3, y0 + (h * 42) / 100);
            b.stroke(x1 - 35, y1, x1 - 35, y0);
            if idx != 11 {
                b.stroke(x1 - 35, ym, x1, ym);
            }
        }
        14..=16 => {
            b.stroke(x0, y0 + (h * 32) / 100, x1 - w / 4, y0 + (h * 32) / 100);
            b.stroke(x0 + w / 3, y0 + (h * 32) / 100, x0 + w / 3, y0);
            b.stroke(x1 - 35, y1, x1 - 35, y0);
            if idx != 16 {
                b.stroke(x1 - w / 4, ym, x1 - 35, ym);
            }
        }
        19 => {
            b.stroke(x0, y0 + h / 5, x1 - w / 5, y0 + h / 5);
            b.stroke(x1 - 35, y1, x1 - 35, y0);
        }
        _ => {
            b.stroke(xm, y1, xm, y0);
        }
    }
}

fn decompose_hiragana(code: u32) -> (u32, u8) {
    match code {
        0x304C | 0x304E | 0x3050 | 0x3052 | 0x3054 | 0x3056 | 0x3058 | 0x305A | 0x305C | 0x305E
        | 0x3060 | 0x3062 | 0x3065 | 0x3067 | 0x3069 | 0x3070 | 0x3073 | 0x3076 | 0x3079
        | 0x307C => (code - 1, 1),
        0x3071 | 0x3074 | 0x3077 | 0x307A | 0x307D => (code - 2, 2),
        0x3041 | 0x3043 | 0x3045 | 0x3047 | 0x3049 | 0x3063 | 0x3083 | 0x3085 | 0x3087 | 0x308E => {
            (code + 1, 0)
        }
        _ => (code, 0),
    }
}

fn emit_hiragana(b: &mut StrokeBuilder, code: u32) {
    let (base, mark) = decompose_hiragana(code);
    match base {
        0x3042 => {
            b.stroke(200, 660, 740, 680);
            b.polyline(&[(430, 770), (410, 440), (430, 140)]);
            b.polyline(&[
                (660, 540),
                (460, 260),
                (240, 210),
                (200, 340),
                (380, 470),
                (700, 440),
                (770, 290),
                (620, 120),
            ]);
        }
        0x3044 => {
            b.polyline(&[(230, 680), (220, 320), (310, 160), (410, 280)]);
            b.polyline(&[(660, 630), (750, 430), (760, 230)]);
        }
        0x3046 => {
            b.stroke(370, 770, 560, 700);
            b.polyline(&[(260, 480), (500, 560), (700, 470), (680, 270), (450, 110)]);
        }
        0x3048 => {
            b.stroke(360, 760, 580, 700);
            b.polyline(&[(240, 540), (660, 560), (230, 150)]);
            b.polyline(&[(460, 340), (640, 160), (800, 160)]);
        }
        0x304A => {
            b.stroke(210, 630, 620, 650);
            b.polyline(&[
                (410, 770),
                (410, 180),
                (250, 200),
                (240, 330),
                (460, 440),
                (720, 420),
                (770, 260),
                (610, 120),
            ]);
            b.stroke(690, 690, 810, 590);
        }
        0x304B => {
            b.polyline(&[(200, 560), (580, 580), (540, 180), (410, 220)]);
            b.polyline(&[(400, 760), (310, 410), (210, 140)]);
            b.stroke(700, 620, 820, 410);
        }
        0x304D => {
            b.stroke(220, 630, 740, 670);
            b.stroke(220, 450, 760, 490);
            b.polyline(&[(420, 780), (540, 340)]);
            b.polyline(&[(270, 250), (350, 130), (670, 140)]);
        }
        0x304F => {
            b.polyline(&[(640, 760), (300, 450), (680, 120)]);
        }
        0x3051 => {
            b.polyline(&[(240, 720), (210, 380), (270, 170), (350, 290)]);
            b.stroke(460, 560, 820, 580);
            b.polyline(&[(650, 740), (650, 340), (540, 130)]);
        }
        0x3053 => {
            b.polyline(&[(250, 650), (520, 670), (710, 620)]);
            b.polyline(&[(220, 270), (330, 160), (740, 160)]);
        }
        0x3055 => {
            b.stroke(210, 590, 770, 630);
            b.polyline(&[(430, 780), (570, 360)]);
            b.polyline(&[(260, 260), (360, 130), (690, 140)]);
        }
        0x3057 => {
            b.polyline(&[(350, 770), (340, 270), (460, 140), (740, 250)]);
        }
        0x3059 => {
            b.stroke(180, 640, 820, 660);
            b.stroke(560, 780, 560, 360);
            b.ring(470, 420, 110, 110);
            b.polyline(&[(570, 380), (540, 200), (380, 100)]);
        }
        0x305B => {
            b.stroke(180, 540, 830, 570);
            b.polyline(&[(640, 760), (630, 420), (540, 450)]);
            b.polyline(&[(340, 740), (340, 210), (510, 150), (760, 160)]);
        }
        0x305D => {
            b.polyline(&[(300, 730), (660, 730), (240, 480), (760, 500)]);
            b.polyline(&[(520, 480), (390, 320), (460, 160), (710, 140)]);
        }
        0x305F => {
            b.stroke(190, 630, 540, 650);
            b.polyline(&[(380, 780), (240, 150)]);
            b.stroke(500, 450, 790, 470);
            b.polyline(&[(480, 230), (580, 150), (800, 160)]);
        }
        0x3061 => {
            b.stroke(210, 640, 740, 660);
            b.polyline(&[
                (430, 780),
                (330, 380),
                (580, 440),
                (750, 340),
                (690, 170),
                (430, 120),
            ]);
        }
        0x3064 => {
            b.polyline(&[(190, 520), (480, 620), (760, 520), (770, 300), (480, 140)]);
        }
        0x3066 => {
            b.polyline(&[(200, 660), (760, 690), (440, 480), (410, 260), (650, 140)]);
        }
        0x3068 => {
            b.polyline(&[(350, 770), (410, 460)]);
            b.polyline(&[(720, 560), (340, 390), (270, 220), (440, 140), (760, 150)]);
        }
        0x306A => {
            b.stroke(190, 630, 540, 650);
            b.polyline(&[(360, 780), (220, 280)]);
            b.stroke(640, 680, 810, 580);
            b.polyline(&[
                (620, 490),
                (620, 190),
                (470, 140),
                (400, 230),
                (560, 280),
                (780, 190),
            ]);
        }
        0x306B => {
            b.polyline(&[(240, 740), (210, 380), (270, 160), (350, 290)]);
            b.stroke(460, 570, 780, 590);
            b.polyline(&[(440, 260), (540, 170), (800, 180)]);
        }
        0x306E => {
            b.polyline(&[
                (500, 640),
                (420, 320),
                (260, 220),
                (190, 360),
                (310, 610),
                (580, 680),
                (790, 530),
                (760, 260),
                (550, 120),
            ]);
        }
        0x306F => {
            b.polyline(&[(230, 740), (210, 380), (270, 160), (340, 280)]);
            b.stroke(460, 580, 820, 600);
            b.polyline(&[
                (670, 750),
                (670, 200),
                (520, 150),
                (450, 240),
                (610, 290),
                (820, 180),
            ]);
        }
        0x3072 => {
            b.polyline(&[
                (210, 620),
                (390, 670),
                (250, 360),
                (330, 170),
                (560, 170),
                (710, 400),
                (780, 660),
                (840, 380),
            ]);
        }
        0x3075 => {
            b.stroke(420, 770, 570, 710);
            b.polyline(&[(430, 530), (560, 420), (530, 210), (380, 160)]);
            b.stroke(210, 430, 290, 240);
            b.stroke(700, 440, 820, 250);
        }
        0x3078 => {
            b.polyline(&[(170, 400), (370, 590), (830, 230)]);
        }
        0x307B => {
            b.polyline(&[(220, 740), (200, 380), (260, 160), (330, 280)]);
            b.stroke(450, 650, 810, 660);
            b.stroke(450, 470, 810, 480);
            b.polyline(&[
                (660, 650),
                (660, 200),
                (520, 150),
                (450, 240),
                (610, 280),
                (820, 180),
            ]);
        }
        0x307E => {
            b.stroke(230, 640, 770, 650);
            b.stroke(240, 470, 750, 480);
            b.polyline(&[
                (520, 780),
                (520, 200),
                (370, 140),
                (310, 230),
                (480, 280),
                (770, 180),
            ]);
        }
        0x307F => {
            b.polyline(&[
                (260, 680),
                (510, 700),
                (350, 250),
                (210, 210),
                (230, 350),
                (520, 420),
                (810, 340),
            ]);
            b.polyline(&[(730, 560), (680, 270), (570, 120)]);
        }
        0x3082 => {
            b.stroke(250, 600, 700, 620);
            b.stroke(240, 420, 690, 440);
            b.polyline(&[(480, 780), (410, 260), (530, 140), (740, 200), (760, 360)]);
        }
        0x3084 => {
            b.polyline(&[(180, 460), (510, 620), (770, 560), (790, 380), (600, 320)]);
            b.stroke(560, 770, 650, 660);
            b.polyline(&[(350, 740), (510, 130)]);
        }
        0x3088 => {
            b.stroke(500, 580, 790, 600);
            b.polyline(&[
                (500, 770),
                (500, 210),
                (350, 140),
                (270, 240),
                (460, 300),
                (780, 190),
            ]);
        }
        0x3089 => {
            b.stroke(360, 770, 570, 700);
            b.polyline(&[
                (320, 560),
                (290, 350),
                (540, 450),
                (740, 370),
                (710, 190),
                (420, 110),
            ]);
        }
        0x308A => {
            b.polyline(&[(280, 740), (260, 420), (350, 500)]);
            b.polyline(&[(660, 760), (680, 360), (470, 110)]);
        }
        0x308B => {
            b.polyline(&[
                (280, 730),
                (660, 740),
                (260, 430),
                (560, 480),
                (760, 370),
                (720, 180),
                (470, 120),
                (340, 200),
                (490, 240),
            ]);
        }
        0x308C => {
            b.stroke(360, 770, 360, 130);
            b.polyline(&[
                (190, 580),
                (380, 620),
                (190, 300),
                (590, 620),
                (700, 200),
                (820, 240),
            ]);
        }
        0x308D => {
            b.polyline(&[
                (280, 730),
                (660, 740),
                (260, 430),
                (560, 480),
                (760, 360),
                (710, 170),
                (440, 110),
            ]);
        }
        0x308F => {
            b.stroke(360, 770, 360, 130);
            b.polyline(&[
                (190, 580),
                (380, 620),
                (190, 300),
                (560, 600),
                (770, 490),
                (750, 240),
                (510, 130),
            ]);
        }
        0x3092 => {
            b.stroke(220, 650, 710, 670);
            b.polyline(&[(440, 780), (290, 410), (540, 470), (600, 320), (570, 200)]);
            b.polyline(&[(760, 440), (420, 310), (380, 160), (740, 150)]);
        }
        0x3093 => {
            b.polyline(&[
                (520, 770),
                (210, 160),
                (460, 400),
                (590, 380),
                (600, 180),
                (760, 200),
                (830, 350),
            ]);
        }
        _ => {
            let phase = (base & 7) as i32;
            b.stroke(210, 640 - phase * 8, 760, 660 - phase * 6);
            b.polyline(&[
                (440 + phase * 10, 760),
                (340, 380),
                (520, 440),
                (730, 330),
                (620, 140),
                (330, 160),
            ]);
        }
    }
    if mark == 1 {
        b.dakuten();
    } else if mark == 2 {
        b.handakuten();
    }
}

fn decompose_katakana(code: u32) -> (u32, u8) {
    match code {
        0x30AC | 0x30AE | 0x30B0 | 0x30B2 | 0x30B4 | 0x30B6 | 0x30B8 | 0x30BA | 0x30BC | 0x30BE
        | 0x30C0 | 0x30C2 | 0x30C5 | 0x30C7 | 0x30C9 | 0x30D0 | 0x30D3 | 0x30D6 | 0x30D9
        | 0x30DC => (code - 1, 1),
        0x30D1 | 0x30D4 | 0x30D7 | 0x30DA | 0x30DD => (code - 2, 2),
        0x30F4 => (0x30A6, 1),
        0x30A1 | 0x30A3 | 0x30A5 | 0x30A7 | 0x30A9 | 0x30C3 | 0x30E3 | 0x30E5 | 0x30E7 | 0x30EE => {
            (code + 1, 0)
        }
        _ => (code, 0),
    }
}

fn emit_katakana(b: &mut StrokeBuilder, code: u32) {
    if code == 0x30FC {
        b.stroke(140, 450, 860, 450);
        return;
    }
    let (base, mark) = decompose_katakana(code);
    match base {
        0x30A2 => {
            b.polyline(&[(190, 700), (800, 700), (620, 490)]);
            b.polyline(&[(490, 560), (460, 290), (280, 120)]);
        }
        0x30A4 => {
            b.stroke(720, 760, 210, 380);
            b.stroke(530, 540, 530, 120);
        }
        0x30A6 => {
            b.stroke(490, 780, 490, 620);
            b.polyline(&[(230, 450), (230, 630), (760, 630), (680, 310), (390, 110)]);
        }
        0x30A8 => {
            b.stroke(240, 680, 750, 680);
            b.stroke(495, 680, 495, 190);
            b.stroke(170, 190, 820, 190);
        }
        0x30AA => {
            b.stroke(190, 580, 810, 580);
            b.polyline(&[(600, 770), (600, 140), (470, 210)]);
            b.stroke(600, 560, 210, 220);
        }
        0x30AB => {
            b.polyline(&[(200, 580), (770, 580), (720, 170), (570, 220)]);
            b.polyline(&[(470, 770), (410, 370), (220, 130)]);
        }
        0x30AD => {
            b.stroke(210, 580, 750, 630);
            b.stroke(170, 360, 820, 410);
            b.stroke(450, 770, 540, 120);
        }
        0x30AF => {
            b.stroke(430, 770, 220, 450);
            b.polyline(&[(390, 640), (750, 640), (580, 300), (310, 110)]);
        }
        0x30B1 => {
            b.stroke(380, 770, 200, 410);
            b.stroke(320, 580, 810, 580);
            b.polyline(&[(580, 580), (520, 290), (330, 120)]);
        }
        0x30B3 => {
            b.polyline(&[(230, 670), (740, 670), (740, 190), (220, 190)]);
        }
        0x30B5 => {
            b.stroke(180, 560, 820, 560);
            b.stroke(350, 750, 350, 380);
            b.polyline(&[(630, 770), (630, 370), (440, 120)]);
        }
        0x30B7 => {
            b.stroke(250, 710, 390, 610);
            b.stroke(190, 520, 340, 420);
            b.polyline(&[(260, 170), (560, 310), (800, 620)]);
        }
        0x30B9 => {
            b.polyline(&[(220, 680), (730, 680), (490, 340), (200, 130)]);
            b.stroke(540, 410, 800, 140);
        }
        0x30BB => {
            b.polyline(&[(180, 510), (810, 580), (630, 370)]);
            b.polyline(&[(380, 760), (380, 200), (780, 200)]);
        }
        0x30BD => {
            b.stroke(240, 700, 380, 480);
            b.polyline(&[(750, 710), (570, 340), (300, 120)]);
        }
        0x30BF => {
            b.stroke(430, 770, 210, 430);
            b.polyline(&[(380, 650), (740, 650), (560, 280), (280, 110)]);
            b.stroke(360, 470, 600, 360);
        }
        0x30C1 => {
            b.stroke(700, 750, 270, 670);
            b.stroke(180, 470, 820, 470);
            b.polyline(&[(510, 700), (500, 300), (310, 120)]);
        }
        0x30C4 => {
            b.stroke(220, 690, 330, 470);
            b.stroke(450, 730, 540, 500);
            b.polyline(&[(780, 690), (620, 320), (340, 120)]);
        }
        0x30C6 => {
            b.stroke(250, 700, 740, 700);
            b.stroke(170, 490, 820, 490);
            b.polyline(&[(520, 490), (470, 260), (310, 120)]);
        }
        0x30C8 => {
            b.stroke(380, 770, 380, 120);
            b.stroke(380, 510, 740, 350);
        }
        0x30CA => {
            b.stroke(180, 560, 820, 560);
            b.polyline(&[(510, 770), (490, 330), (290, 120)]);
        }
        0x30CB => {
            b.stroke(260, 600, 730, 600);
            b.stroke(170, 250, 830, 250);
        }
        0x30CE => {
            b.polyline(&[(700, 750), (540, 360), (260, 120)]);
        }
        0x30CF => {
            b.stroke(360, 670, 180, 180);
            b.stroke(620, 670, 820, 180);
        }
        0x30D2 => {
            b.stroke(310, 530, 760, 630);
            b.polyline(&[(300, 750), (300, 200), (770, 200)]);
        }
        0x30D5 => {
            b.polyline(&[(210, 680), (760, 680), (590, 310), (280, 120)]);
        }
        0x30D8 => {
            b.polyline(&[(170, 400), (370, 600), (830, 220)]);
        }
        0x30DB => {
            b.stroke(190, 600, 810, 600);
            b.polyline(&[(500, 770), (500, 140), (380, 200)]);
            b.stroke(320, 440, 200, 220);
            b.stroke(670, 440, 810, 220);
        }
        0x30DE => {
            b.polyline(&[(190, 660), (800, 660), (560, 380)]);
            b.stroke(410, 470, 660, 160);
        }
        0x30DF => {
            b.stroke(270, 720, 720, 630);
            b.stroke(250, 490, 710, 400);
            b.stroke(220, 240, 760, 130);
        }
        0x30E1 => {
            b.polyline(&[(690, 760), (520, 360), (250, 120)]);
            b.stroke(310, 580, 720, 290);
        }
        0x30E2 => {
            b.stroke(240, 680, 740, 680);
            b.stroke(180, 450, 820, 450);
            b.polyline(&[(480, 680), (480, 190), (780, 190)]);
        }
        0x30E4 => {
            b.polyline(&[(180, 500), (800, 620), (620, 370)]);
            b.stroke(390, 760, 550, 120);
        }
        0x30E6 => {
            b.polyline(&[(260, 620), (690, 620), (640, 220)]);
            b.stroke(170, 220, 830, 220);
        }
        0x30E8 => {
            b.polyline(&[(240, 680), (720, 680), (720, 190)]);
            b.stroke(260, 440, 720, 440);
            b.stroke(220, 190, 720, 190);
        }
        0x30E9 => {
            b.stroke(270, 710, 710, 710);
            b.polyline(&[(200, 520), (770, 520), (610, 250), (330, 120)]);
        }
        0x30EA => {
            b.stroke(320, 730, 320, 380);
            b.polyline(&[(670, 760), (670, 350), (420, 120)]);
        }
        0x30EB => {
            b.polyline(&[(340, 720), (310, 330), (190, 140)]);
            b.polyline(&[(550, 760), (550, 160), (810, 360)]);
        }
        0x30EC => {
            b.polyline(&[(300, 760), (300, 160), (790, 400)]);
        }
        0x30ED => {
            b.stroke(230, 680, 760, 680);
            b.stroke(760, 680, 760, 190);
            b.stroke(760, 190, 230, 190);
            b.stroke(230, 190, 230, 680);
        }
        0x30EF => {
            b.stroke(230, 680, 230, 440);
            b.polyline(&[(230, 680), (760, 680), (630, 300), (350, 120)]);
        }
        0x30F2 => {
            b.polyline(&[(220, 680), (760, 680), (590, 290), (300, 120)]);
            b.stroke(230, 460, 680, 460);
        }
        0x30F3 => {
            b.stroke(240, 680, 420, 550);
            b.polyline(&[(250, 170), (560, 320), (800, 640)]);
        }
        _ => {
            let phase = (base & 7) as i32;
            b.polyline(&[
                (210, 680 - phase * 6),
                (770, 680 - phase * 6),
                (560, 320),
                (280, 130),
            ]);
            b.stroke(260 + phase * 18, 470, 740, 470);
        }
    }
    if mark == 1 {
        b.dakuten();
    } else if mark == 2 {
        b.handakuten();
    }
}

fn emit_cjk_ideograph(b: &mut StrokeBuilder, code: u32) {
    match code {
        0x4E00 => b.stroke(140, 440, 860, 440),
        0x4E8C => {
            b.stroke(220, 620, 780, 620);
            b.stroke(140, 240, 860, 240);
        }
        0x4E09 => {
            b.stroke(210, 690, 790, 690);
            b.stroke(270, 450, 730, 450);
            b.stroke(140, 200, 860, 200);
        }
        0x5341 => {
            b.stroke(150, 480, 850, 480);
            b.stroke(500, 810, 500, 100);
        }
        0x4EBA => {
            b.polyline(&[(500, 800), (420, 420), (160, 110)]);
            b.polyline(&[(470, 490), (630, 280), (840, 110)]);
        }
        0x5927 => {
            b.stroke(160, 560, 840, 560);
            b.polyline(&[(500, 810), (460, 440), (160, 110)]);
            b.polyline(&[(500, 520), (680, 280), (850, 110)]);
        }
        0x5C0F => {
            b.polyline(&[(500, 800), (500, 140), (390, 200)]);
            b.stroke(300, 570, 170, 260);
            b.stroke(700, 570, 830, 260);
        }
        0x53E3 => {
            b.stroke(210, 690, 790, 690);
            b.stroke(790, 690, 790, 190);
            b.stroke(790, 190, 210, 190);
            b.stroke(210, 190, 210, 690);
        }
        0x65E5 => {
            b.stroke(240, 760, 760, 760);
            b.stroke(760, 760, 760, 140);
            b.stroke(760, 140, 240, 140);
            b.stroke(240, 140, 240, 760);
            b.stroke(240, 460, 760, 460);
        }
        0x672C => {
            b.stroke(160, 610, 840, 610);
            b.stroke(500, 820, 500, 90);
            b.stroke(500, 600, 170, 210);
            b.stroke(500, 600, 830, 210);
            b.stroke(280, 260, 720, 260);
        }
        0x4E2D => {
            b.stroke(200, 640, 800, 640);
            b.stroke(800, 640, 800, 320);
            b.stroke(800, 320, 200, 320);
            b.stroke(200, 320, 200, 640);
            b.stroke(500, 830, 500, 80);
        }
        0x6587 => {
            b.stroke(500, 810, 500, 660);
            b.stroke(150, 650, 850, 650);
            b.polyline(&[(690, 650), (500, 340), (170, 110)]);
            b.polyline(&[(310, 650), (500, 340), (830, 110)]);
        }
        0x6F22 => {
            b.stroke(160, 730, 240, 650);
            b.stroke(140, 520, 230, 440);
            b.stroke(160, 170, 250, 360);
            b.stroke(330, 710, 850, 710);
            b.stroke(470, 800, 470, 610);
            b.stroke(700, 800, 700, 610);
            b.stroke(380, 560, 800, 560);
            b.stroke(380, 560, 380, 370);
            b.stroke(800, 560, 800, 370);
            b.stroke(380, 370, 800, 370);
            b.stroke(340, 250, 840, 250);
            b.polyline(&[(590, 560), (570, 260), (340, 100)]);
            b.stroke(590, 250, 850, 100);
        }
        0x5B57 => {
            b.stroke(500, 820, 500, 700);
            b.stroke(180, 690, 820, 690);
            b.stroke(180, 690, 180, 540);
            b.stroke(820, 690, 820, 540);
            b.polyline(&[(290, 540), (700, 540), (510, 410)]);
            b.polyline(&[(510, 430), (510, 110), (390, 170)]);
            b.stroke(170, 350, 830, 350);
        }
        _ => {
            let h1 = (code.wrapping_mul(2654435761)) >> 16;
            let layout = h1 & 3;
            match layout {
                0 => {
                    b.stroke(160, 730, 370, 730);
                    b.stroke(265, 790, 265, 130);
                    b.stroke(160, 460, 380, 460);
                    b.stroke(160, 210, 390, 290);
                    b.stroke(460, 750, 840, 750);
                    b.stroke(650, 750, 650, 140);
                    b.stroke(470, 470, 830, 470);
                    b.stroke(440, 180, 850, 180);
                }
                1 => {
                    b.stroke(210, 750, 790, 750);
                    b.stroke(500, 820, 500, 510);
                    b.stroke(240, 560, 760, 560);
                    b.stroke(230, 410, 770, 410);
                    b.stroke(230, 410, 230, 140);
                    b.stroke(770, 410, 770, 140);
                    b.stroke(230, 140, 770, 140);
                    b.stroke(230, 275, 770, 275);
                }
                2 => {
                    b.stroke(180, 750, 820, 750);
                    b.stroke(500, 810, 500, 110);
                    b.stroke(220, 530, 780, 530);
                    b.stroke(500, 530, 180, 150);
                    b.stroke(500, 530, 820, 150);
                }
                _ => {
                    b.stroke(200, 740, 800, 740);
                    b.stroke(200, 740, 200, 140);
                    b.stroke(800, 740, 800, 140);
                    b.stroke(340, 540, 660, 540);
                    b.stroke(500, 680, 500, 260);
                    b.stroke(330, 330, 670, 330);
                    b.stroke(200, 140, 800, 140);
                }
            }
            if (h1 & 4) != 0 {
                b.stroke(320, 640, 680, 640);
            }
            if (h1 & 8) != 0 {
                b.stroke(380, 210, 620, 210);
            }
        }
    }
}
