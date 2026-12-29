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

const fn is_small_kana_offset(off: u32) -> bool {
    matches!(
        off,
        0x01 | 0x03 | 0x05 | 0x07 | 0x09 | 0x23 | 0x43 | 0x45 | 0x47 | 0x4E
    )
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
            let small_kana =
                (code >= 0x3040 && code < 0x30A0 && is_small_kana_offset(code - 0x3040))
                    || (code >= 0x30A0 && code < 0x3100 && is_small_kana_offset(code - 0x30A0));
            FallbackGlyphMetrics {
                script_group: group,
                advance_units_1000: if small_kana { 840 } else { 960 },
                ascender_units_1000: 880,
                descender_units_1000: -120,
                stroke_width_units_1000: 78,
                is_fullwidth: true,
            }
        }
        FallbackScriptGroup::CjkIdeograph => FallbackGlyphMetrics {
            script_group: group,
            advance_units_1000: 1000,
            ascender_units_1000: 880,
            descender_units_1000: -120,
            stroke_width_units_1000: 78,
            is_fullwidth: true,
        },
        FallbackScriptGroup::SymbolsEmoji => {
            let wide = code >= 0x1F000
                || code == 0x2699
                || matches!(code, 0x2700..=0x27BF | 0x3000..=0x303F);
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
        emit_kana(&mut b, code, 0x3040);
        return Some(b.finish());
    }
    if (0x30A1..=0x30FA).contains(&code) || (0x30FC..=0x30FF).contains(&code) {
        emit_kana(&mut b, code, 0x30A0);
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

    fn strokes(&mut self, segs: &[[i32; 4]]) {
        for &[x0, y0, x1, y1] in segs {
            self.stroke(x0, y0, x1, y1);
        }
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

    fn emit_script(&mut self, spec: &str) {
        for part in spec.split(';') {
            if let Some(rest) = part.strip_prefix('R') {
                let mut nums = [0i32; 4];
                let mut count = 0usize;
                for tok in rest.split(',') {
                    if let (Some(slot), Ok(v)) = (nums.get_mut(count), tok.parse::<i32>()) {
                        *slot = v;
                        count += 1;
                    }
                }
                if count == 4 {
                    self.ring(nums[0], nums[1], nums[2], nums[3]);
                }
            } else {
                let mut pts = [(0i32, 0i32); 16];
                let mut count = 0usize;
                for pair in part.split(' ') {
                    if let Some((xs, ys)) = pair.split_once(',') {
                        if let (Some(slot), Ok(x), Ok(y)) =
                            (pts.get_mut(count), xs.parse::<i32>(), ys.parse::<i32>())
                        {
                            *slot = (x, y);
                            count += 1;
                        }
                    }
                }
                if count >= 2 {
                    self.polyline(&pts[..count]);
                }
            }
        }
    }

    fn dakuten(&mut self) {
        self.strokes(&[[760, 740, 825, 675], [845, 740, 910, 675]]);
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
    let (xm, ym) = ((x0 + x1) / 2, (y0 + y1) / 2);
    let (w, h) = ((x1 - x0).max(40), (y1 - y0).max(40));
    match idx {
        0 => b.strokes(&[[x0, y1, x1, y1], [x1, y1, x1, y0]]),
        1 => b.strokes(&[
            [x0, y1, xm - 15, y1],
            [xm - 15, y1, xm - 15, y0],
            [xm + 15, y1, x1, y1],
            [x1, y1, x1, y0],
        ]),
        2 => b.strokes(&[[x0, y1, x0, y0], [x0, y0, x1, y0]]),
        3 | 4 => {
            b.strokes(&[[x0, y1, x1, y1], [x0, y1, x0, y0], [x0, y0, x1, y0]]);
            if idx == 4 {
                b.stroke(x0 + w / 3, y1, x0 + w / 3, y0);
            }
        }
        5 => b.strokes(&[
            [x0, y1, x1, y1],
            [x1, y1, x1, ym],
            [x0, ym, x1, ym],
            [x0, ym, x0, y0],
            [x0, y0, x1, y0],
        ]),
        6 => b.strokes(&[
            [x0, y1, x1, y1],
            [x1, y1, x1, y0],
            [x1, y0, x0, y0],
            [x0, y0, x0, y1],
        ]),
        7 | 8 => {
            b.strokes(&[
                [x0, y1, x0, y0],
                [x1, y1, x1, y0],
                [x0, ym, x1, ym],
                [x0, y0, x1, y0],
            ]);
            if idx == 8 {
                b.stroke(xm, y1, xm, y0);
            }
        }
        9 | 10 => {
            b.strokes(&[[xm, y1, x0, y0], [xm, y1 - h / 4, x1, y0]]);
            if idx == 10 {
                b.stroke(xm + w / 5, y1, x1, y0);
            }
        }
        11 => b.ring(xm, ym, (w * 42) / 100, (h * 42) / 100),
        12 | 13 => {
            b.strokes(&[[x0, y1, x1, y1], [xm, y1, x0, y0], [xm, ym, x1, y0]]);
            if idx == 13 {
                b.stroke(xm + w / 5, y1, x1, y0);
            }
        }
        14 => b.strokes(&[
            [xm - w / 5, y1, xm + w / 5, y1],
            [x0, y1 - h / 5, x1, y1 - h / 5],
            [xm, y1 - h / 5, x0, y0],
            [xm, ym, x1, y0],
        ]),
        15 => b.strokes(&[[x0, y1, x1, y1], [x1, y1, x1, y0], [x0, ym, x1, ym]]),
        16 => b.strokes(&[
            [x0, y1, x1, y1],
            [x0, ym, x1, ym],
            [x0, y0, x1, y0],
            [x0, y1, x0, y0],
        ]),
        17 => b.strokes(&[
            [x0, y1, x1, y1],
            [x0, y0, x1, y0],
            [x0 + w / 4, y1, x0 + w / 4, y0],
            [x1 - w / 4, y1, x1 - w / 4, y0],
        ]),
        _ => {
            b.strokes(&[
                [xm - w / 5, y1, xm + w / 5, y1],
                [x0, y1 - h / 5, x1, y1 - h / 5],
            ]);
            b.ring(xm, y0 + (h * 34) / 100, (w * 34) / 100, (h * 30) / 100);
        }
    }
}

fn emit_hangul_vowel(b: &mut StrokeBuilder, idx: u8, x0: i32, x1: i32, y0: i32, y1: i32) {
    let (xm, ym) = ((x0 + x1) / 2, (y0 + y1) / 2);
    let (w, h) = ((x1 - x0).max(40), (y1 - y0).max(40));
    let v_x = x0 + (w * 45) / 100;
    let dy = h / 7;
    match idx {
        0..=3 => {
            let has_i = matches!(idx, 1 | 3);
            let stem_x = if has_i { v_x - 30 } else { v_x };
            b.stroke(stem_x, y1, stem_x, y0);
            if has_i {
                b.stroke(x1, y1, x1, y0);
            }
            if idx >= 2 {
                b.strokes(&[
                    [stem_x, ym + dy, x1, ym + dy],
                    [stem_x, ym - dy, x1, ym - dy],
                ]);
            } else {
                b.stroke(stem_x, ym, x1, ym);
            }
        }
        4..=7 => {
            let has_i = matches!(idx, 5 | 7);
            let stem_x = if has_i { v_x } else { x1 - 30 };
            b.stroke(stem_x, y1, stem_x, y0);
            if has_i {
                b.stroke(x1, y1, x1, y0);
            }
            if idx >= 6 {
                b.strokes(&[
                    [x0, ym + dy, stem_x, ym + dy],
                    [x0, ym - dy, stem_x, ym - dy],
                ]);
            } else {
                b.stroke(x0, ym, stem_x, ym);
            }
        }
        8 | 12 => {
            let bar_y = y0 + h / 3;
            b.stroke(x0, bar_y, x1, bar_y);
            if idx == 8 {
                b.stroke(xm, bar_y, xm, y1);
            } else {
                b.strokes(&[
                    [xm - w / 7, bar_y, xm - w / 7, y1],
                    [xm + w / 7, bar_y, xm + w / 7, y1],
                ]);
            }
        }
        13 | 17 => {
            let bar_y = y1 - h / 3;
            b.stroke(x0, bar_y, x1, bar_y);
            if idx == 13 {
                b.stroke(xm, bar_y, xm, y0);
            } else {
                b.strokes(&[
                    [xm - w / 7, bar_y, xm - w / 7, y0],
                    [xm + w / 7, bar_y, xm + w / 7, y0],
                ]);
            }
        }
        18 => b.stroke(x0, ym, x1, ym),
        9..=11 => {
            let by = y0 + h / 5;
            b.strokes(&[
                [x0, by, x1 - w / 4, by],
                [x0 + w / 3, by, x0 + w / 3, y0 + (h * 42) / 100],
                [x1 - 35, y1, x1 - 35, y0],
            ]);
            if idx != 11 {
                b.stroke(x1 - 35, ym, x1, ym);
            }
        }
        14..=16 => {
            let by = y0 + (h * 32) / 100;
            b.strokes(&[
                [x0, by, x1 - w / 4, by],
                [x0 + w / 3, by, x0 + w / 3, y0],
                [x1 - 35, y1, x1 - 35, y0],
            ]);
            if idx != 16 {
                b.stroke(x1 - w / 4, ym, x1 - 35, ym);
            }
        }
        19 => b.strokes(&[
            [x0, y0 + h / 5, x1 - w / 5, y0 + h / 5],
            [x1 - 35, y1, x1 - 35, y0],
        ]),
        _ => b.stroke(xm, y1, xm, y0),
    }
}

fn decompose_kana(code: u32, block_base: u32) -> (u32, u8) {
    if block_base == 0x30A0 && code == 0x30F4 {
        return (0x30A6, 1);
    }
    let Some(off) = code.checked_sub(block_base) else {
        return (code, 0);
    };
    match off {
        0x0C | 0x0E | 0x10 | 0x12 | 0x14 | 0x16 | 0x18 | 0x1A | 0x1C | 0x1E | 0x20 | 0x22
        | 0x25 | 0x27 | 0x29 | 0x30 | 0x33 | 0x36 | 0x39 | 0x3C => (code - 1, 1),
        0x31 | 0x34 | 0x37 | 0x3A | 0x3D => (code - 2, 2),
        o if is_small_kana_offset(o) => (code + 1, 0),
        _ => (code, 0),
    }
}

fn lookup_glyph_script(key: u32) -> Option<&'static str> {
    for line in FALLBACK_GLYPH_SCRIPTS.lines() {
        if let Some((hex, body)) = line.split_once(':') {
            if u32::from_str_radix(hex, 16).ok() == Some(key) {
                return Some(body);
            }
        }
    }
    None
}

fn emit_kana(b: &mut StrokeBuilder, code: u32, block_base: u32) {
    if code == 0x30FC {
        b.stroke(140, 450, 860, 450);
        return;
    }
    let (base, mark) = decompose_kana(code, block_base);
    if let Some(script) = lookup_glyph_script(base) {
        b.emit_script(script);
    } else if block_base == 0x3040 {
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
    } else {
        let phase = (base & 7) as i32;
        b.polyline(&[
            (210, 680 - phase * 6),
            (770, 680 - phase * 6),
            (560, 320),
            (280, 130),
        ]);
        b.stroke(260 + phase * 18, 470, 740, 470);
    }
    if mark == 1 {
        b.dakuten();
    } else if mark == 2 {
        b.handakuten();
    }
}

fn emit_cjk_ideograph(b: &mut StrokeBuilder, code: u32) {
    if let Some(script) = lookup_glyph_script(code) {
        b.emit_script(script);
        return;
    }
    let h1 = (code.wrapping_mul(2654435761)) >> 16;
    if let Some(script) = lookup_glyph_script(h1 & 3) {
        b.emit_script(script);
    }
    if (h1 & 4) != 0 {
        b.stroke(320, 640, 680, 640);
    }
    if (h1 & 8) != 0 {
        b.stroke(380, 210, 620, 210);
    }
}

const FALLBACK_GLYPH_SCRIPTS: &str = "\
3042:200,660 740,680;430,770 410,440 430,140;660,540 460,260 240,210 200,340 380,470 700,440 770,290 620,120
3044:230,680 220,320 310,160 410,280;660,630 750,430 760,230
3046:370,770 560,700;260,480 500,560 700,470 680,270 450,110
3048:360,760 580,700;240,540 660,560 230,150;460,340 640,160 800,160
304A:210,630 620,650;410,770 410,180 250,200 240,330 460,440 720,420 770,260 610,120;690,690 810,590
304B:200,560 580,580 540,180 410,220;400,760 310,410 210,140;700,620 820,410
304D:220,630 740,670;220,450 760,490;420,780 540,340;270,250 350,130 670,140
304F:640,760 300,450 680,120
3051:240,720 210,380 270,170 350,290;460,560 820,580;650,740 650,340 540,130
3053:250,650 520,670 710,620;220,270 330,160 740,160
3055:210,590 770,630;430,780 570,360;260,260 360,130 690,140
3057:350,770 340,270 460,140 740,250
3059:180,640 820,660;560,780 560,360;R470,420,110,110;570,380 540,200 380,100
305B:180,540 830,570;640,760 630,420 540,450;340,740 340,210 510,150 760,160
305D:300,730 660,730 240,480 760,500;520,480 390,320 460,160 710,140
305F:190,630 540,650;380,780 240,150;500,450 790,470;480,230 580,150 800,160
3061:210,640 740,660;430,780 330,380 580,440 750,340 690,170 430,120
3064:190,520 480,620 760,520 770,300 480,140
3066:200,660 760,690 440,480 410,260 650,140
3068:350,770 410,460;720,560 340,390 270,220 440,140 760,150
306A:190,630 540,650;360,780 220,280;640,680 810,580;620,490 620,190 470,140 400,230 560,280 780,190
306B:240,740 210,380 270,160 350,290;460,570 780,590;440,260 540,170 800,180
306E:500,640 420,320 260,220 190,360 310,610 580,680 790,530 760,260 550,120
306F:230,740 210,380 270,160 340,280;460,580 820,600;670,750 670,200 520,150 450,240 610,290 820,180
3072:210,620 390,670 250,360 330,170 560,170 710,400 780,660 840,380
3075:420,770 570,710;430,530 560,420 530,210 380,160;210,430 290,240;700,440 820,250
3078:170,400 370,590 830,230
307B:220,740 200,380 260,160 330,280;450,650 810,660;450,470 810,480;660,650 660,200 520,150 450,240 610,280 820,180
307E:230,640 770,650;240,470 750,480;520,780 520,200 370,140 310,230 480,280 770,180
307F:260,680 510,700 350,250 210,210 230,350 520,420 810,340;730,560 680,270 570,120
3082:250,600 700,620;240,420 690,440;480,780 410,260 530,140 740,200 760,360
3084:180,460 510,620 770,560 790,380 600,320;560,770 650,660;350,740 510,130
3088:500,580 790,600;500,770 500,210 350,140 270,240 460,300 780,190
3089:360,770 570,700;320,560 290,350 540,450 740,370 710,190 420,110
308A:280,740 260,420 350,500;660,760 680,360 470,110
308B:280,730 660,740 260,430 560,480 760,370 720,180 470,120 340,200 490,240
308C:360,770 360,130;190,580 380,620 190,300 590,620 700,200 820,240
308D:280,730 660,740 260,430 560,480 760,360 710,170 440,110
308F:360,770 360,130;190,580 380,620 190,300 560,600 770,490 750,240 510,130
3092:220,650 710,670;440,780 290,410 540,470 600,320 570,200;760,440 420,310 380,160 740,150
3093:520,770 210,160 460,400 590,380 600,180 760,200 830,350
30A2:190,700 800,700 620,490;490,560 460,290 280,120
30A4:720,760 210,380;530,540 530,120
30A6:490,780 490,620;230,450 230,630 760,630 680,310 390,110
30A8:240,680 750,680;495,680 495,190;170,190 820,190
30AA:190,580 810,580;600,770 600,140 470,210;600,560 210,220
30AB:200,580 770,580 720,170 570,220;470,770 410,370 220,130
30AD:210,580 750,630;170,360 820,410;450,770 540,120
30AF:430,770 220,450;390,640 750,640 580,300 310,110
30B1:380,770 200,410;320,580 810,580;580,580 520,290 330,120
30B3:230,670 740,670 740,190 220,190
30B5:180,560 820,560;350,750 350,380;630,770 630,370 440,120
30B7:250,710 390,610;190,520 340,420;260,170 560,310 800,620
30B9:220,680 730,680 490,340 200,130;540,410 800,140
30BB:180,510 810,580 630,370;380,760 380,200 780,200
30BD:240,700 380,480;750,710 570,340 300,120
30BF:430,770 210,430;380,650 740,650 560,280 280,110;360,470 600,360
30C1:700,750 270,670;180,470 820,470;510,700 500,300 310,120
30C4:220,690 330,470;450,730 540,500;780,690 620,320 340,120
30C6:250,700 740,700;170,490 820,490;520,490 470,260 310,120
30C8:380,770 380,120;380,510 740,350
30CA:180,560 820,560;510,770 490,330 290,120
30CB:260,600 730,600;170,250 830,250
30CE:700,750 540,360 260,120
30CF:360,670 180,180;620,670 820,180
30D2:310,530 760,630;300,750 300,200 770,200
30D5:210,680 760,680 590,310 280,120
30D8:170,400 370,600 830,220
30DB:190,600 810,600;500,770 500,140 380,200;320,440 200,220;670,440 810,220
30DE:190,660 800,660 560,380;410,470 660,160
30DF:270,720 720,630;250,490 710,400;220,240 760,130
30E1:690,760 520,360 250,120;310,580 720,290
30E2:240,680 740,680;180,450 820,450;480,680 480,190 780,190
30E4:180,500 800,620 620,370;390,760 550,120
30E6:260,620 690,620 640,220;170,220 830,220
30E8:240,680 720,680 720,190;260,440 720,440;220,190 720,190
30E9:270,710 710,710;200,520 770,520 610,250 330,120
30EA:320,730 320,380;670,760 670,350 420,120
30EB:340,720 310,330 190,140;550,760 550,160 810,360
30EC:300,760 300,160 790,400
30ED:230,680 760,680;760,680 760,190;760,190 230,190;230,190 230,680
30EF:230,680 230,440;230,680 760,680 630,300 350,120
30F2:220,680 760,680 590,290 300,120;230,460 680,460
30F3:240,680 420,550;250,170 560,320 800,640
4E00:140,440 860,440
4E8C:220,620 780,620;140,240 860,240
4E09:210,690 790,690;270,450 730,450;140,200 860,200
5341:150,480 850,480;500,810 500,100
4EBA:500,800 420,420 160,110;470,490 630,280 840,110
5927:160,560 840,560;500,810 460,440 160,110;500,520 680,280 850,110
5C0F:500,800 500,140 390,200;300,570 170,260;700,570 830,260
53E3:210,690 790,690;790,690 790,190;790,190 210,190;210,190 210,690
65E5:240,760 760,760;760,760 760,140;760,140 240,140;240,140 240,760;240,460 760,460
672C:160,610 840,610;500,820 500,90;500,600 170,210;500,600 830,210;280,260 720,260
4E2D:200,640 800,640;800,640 800,320;800,320 200,320;200,320 200,640;500,830 500,80
6587:500,810 500,660;150,650 850,650;690,650 500,340 170,110;310,650 500,340 830,110
6F22:160,730 240,650;140,520 230,440;160,170 250,360;330,710 850,710;470,800 470,610;700,800 700,610;380,560 800,560;380,560 380,370;800,560 800,370;380,370 800,370;340,250 840,250;590,560 570,260 340,100;590,250 850,100
5B57:500,820 500,700;180,690 820,690;180,690 180,540;820,690 820,540;290,540 700,540 510,410;510,430 510,110 390,170;170,350 830,350
0000:160,730 370,730;265,790 265,130;160,460 380,460;160,210 390,290;460,750 840,750;650,750 650,140;470,470 830,470;440,180 850,180
0001:210,750 790,750;500,820 500,510;240,560 760,560;230,410 770,410;230,410 230,140;770,410 770,140;230,140 770,140;230,275 770,275
0002:180,750 820,750;500,810 500,110;220,530 780,530;500,530 180,150;500,530 820,150
0003:200,740 800,740;200,740 200,140;800,740 800,140;340,540 660,540;500,680 500,260;330,330 670,330;200,140 800,140";

#[cfg(test)]
mod fallback_metrics_tests {
    use super::*;

    #[test]
    fn cjk_and_symbol_emoji_fallback_advances_match_fullwidth_squares() {
        let han = fallback_glyph_metrics('漢');
        assert_eq!(han.advance_units_1000, 1000);
        assert!(han.is_fullwidth);

        let kana = fallback_glyph_metrics('あ');
        assert_eq!(kana.advance_units_1000, 960);
        assert!(kana.is_fullwidth);

        let small_kana = fallback_glyph_metrics('っ');
        assert_eq!(small_kana.advance_units_1000, 840);

        let check_sym = fallback_glyph_metrics('✅');
        assert!(check_sym.is_fullwidth);
        assert_eq!(check_sym.advance_units_1000, 1000);
    }
}
