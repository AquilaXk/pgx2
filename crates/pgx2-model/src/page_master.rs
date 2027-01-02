#![forbid(unsafe_code)]

use crate::rich::RgbaColor;
use crate::section::SectionStartKind;
use crate::{ModelError, TextAlignment, MSG_HEADER_FOOTER_FRAGMENT};
use pgx2_contracts::{Q26Pt, RectQ26, SecurityBudget};
use pgx2_wire::{
    decode_reference, encode_reference, ArchiveObject, ObjectId, RawMessage, WireError,
};
use std::collections::BTreeMap;

/// Native `TP.PageTemplateArchive` (`10017`) message type identifier.
#[doc(hidden)]
pub const MSG_PAGE_TEMPLATE: u32 = 10_017;
pub const MSG_PAGE_MASTER: u32 = 10_144;
pub const MSG_PAGE_MASTER_LEGACY: u32 = 10_815;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum DocumentMode {
    #[default]
    WordProcessing = 0,
    PageLayout = 1,
}

impl DocumentMode {
    #[inline]
    pub const fn has_body_flow(self) -> bool {
        matches!(self, DocumentMode::WordProcessing)
    }

    #[inline]
    pub const fn from_has_body_flag(has_body: bool) -> Self {
        if has_body {
            DocumentMode::WordProcessing
        } else {
            DocumentMode::PageLayout
        }
    }

    #[inline]
    pub const fn short_name(self) -> &'static str {
        match self {
            DocumentMode::WordProcessing => "word-processing",
            DocumentMode::PageLayout => "page-layout",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PageOrientation {
    Portrait = 0,
    Landscape = 1,
}

impl PageOrientation {
    #[inline]
    pub const fn from_u64(v: u64) -> Self {
        match v {
            1 => PageOrientation::Landscape,
            _ => PageOrientation::Portrait,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PaperPreset {
    IsoA3,
    IsoA4,
    IsoA5,
    IsoB5,
    UsLetter,
    UsLegal,
    UsTabloid,
    JisB5,
    Korean4x6Crown,
    Custom,
}

impl PaperPreset {
    pub fn from_paper_id(id: &str) -> Self {
        let norm = id.trim().to_ascii_lowercase();
        match norm.as_str() {
            "iso-a3" | "a3" => PaperPreset::IsoA3,
            "iso-a4" | "a4" => PaperPreset::IsoA4,
            "iso-a5" | "a5" => PaperPreset::IsoA5,
            "iso-b5" => PaperPreset::IsoB5,
            "na-letter" | "us-letter" | "letter" => PaperPreset::UsLetter,
            "na-legal" | "us-legal" | "legal" => PaperPreset::UsLegal,
            "na-ledger" | "us-tabloid" | "tabloid" => PaperPreset::UsTabloid,
            "jis-b5" | "b5" => PaperPreset::JisB5,
            "kr-4x6" | "korean-4x6-crown" => PaperPreset::Korean4x6Crown,
            _ => PaperPreset::Custom,
        }
    }

    pub const fn canonical_id(self) -> &'static str {
        match self {
            PaperPreset::IsoA3 => "iso-a3",
            PaperPreset::IsoA4 => "iso-a4",
            PaperPreset::IsoA5 => "iso-a5",
            PaperPreset::IsoB5 => "iso-b5",
            PaperPreset::UsLetter => "na-letter",
            PaperPreset::UsLegal => "na-legal",
            PaperPreset::UsTabloid => "na-ledger",
            PaperPreset::JisB5 => "jis-b5",
            PaperPreset::Korean4x6Crown => "kr-4x6",
            PaperPreset::Custom => "custom",
        }
    }

    pub const fn portrait_dimensions_pt(self) -> (f32, f32) {
        match self {
            PaperPreset::IsoA3 => (841.89, 1190.55),
            PaperPreset::IsoA4 => (595.28, 841.89),
            PaperPreset::IsoA5 => (419.53, 595.28),
            PaperPreset::IsoB5 => (498.90, 708.66),
            PaperPreset::UsLetter => (612.00, 792.00),
            PaperPreset::UsLegal => (612.00, 1008.00),
            PaperPreset::UsTabloid => (792.00, 1224.00),
            PaperPreset::JisB5 => (515.91, 728.50),
            PaperPreset::Korean4x6Crown => (532.91, 728.50),
            PaperPreset::Custom => (595.28, 841.89),
        }
    }

    pub const fn dimensions_for_orientation(self, orientation: PageOrientation) -> (f32, f32) {
        let (w, h) = self.portrait_dimensions_pt();
        match orientation {
            PageOrientation::Portrait => (w, h),
            PageOrientation::Landscape => (h, w),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PageParity {
    RectoOdd = 0,
    VersoEven = 1,
}

impl PageParity {
    #[inline]
    pub const fn from_zero_based_page(page_index: usize, start_on_recto: bool) -> Self {
        let is_even_idx = (page_index & 1) == 0;
        if start_on_recto {
            if is_even_idx {
                PageParity::RectoOdd
            } else {
                PageParity::VersoEven
            }
        } else if is_even_idx {
            PageParity::VersoEven
        } else {
            PageParity::RectoOdd
        }
    }

    #[inline]
    pub const fn is_recto(self) -> bool {
        matches!(self, PageParity::RectoOdd)
    }

    #[inline]
    pub const fn is_verso(self) -> bool {
        matches!(self, PageParity::VersoEven)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct FacingPagesSpec {
    pub enabled: bool,
    pub inner_margin_pt: f32,
    pub outer_margin_pt: f32,
    pub binding_gutter_pt: f32,
    pub creep_per_sheet_pt: f32,
    pub sheets_per_signature: u16,
    pub start_on_recto: bool,
}

impl Default for FacingPagesSpec {
    fn default() -> Self {
        Self {
            enabled: false,
            inner_margin_pt: 68.0,
            outer_margin_pt: 48.0,
            binding_gutter_pt: 0.0,
            creep_per_sheet_pt: 0.0,
            sheets_per_signature: 4,
            start_on_recto: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedHorizontalMarginsQ26 {
    pub parity: PageParity,
    pub left_margin_q26: Q26Pt,
    pub right_margin_q26: Q26Pt,
    pub binding_edge_q26: Q26Pt,
    pub creep_adjustment_q26: Q26Pt,
}

impl FacingPagesSpec {
    pub fn mirrored(inner_margin_pt: f32, outer_margin_pt: f32, binding_gutter_pt: f32) -> Self {
        Self {
            enabled: true,
            inner_margin_pt,
            outer_margin_pt,
            binding_gutter_pt,
            creep_per_sheet_pt: 0.0,
            sheets_per_signature: 4,
            start_on_recto: true,
        }
    }

    pub fn resolve_horizontal_margins_q26(
        &self,
        page_index: usize,
        fallback_left_pt: f32,
        fallback_right_pt: f32,
    ) -> ResolvedHorizontalMarginsQ26 {
        let parity = PageParity::from_zero_based_page(page_index, self.start_on_recto);
        if !self.enabled {
            return ResolvedHorizontalMarginsQ26 {
                parity,
                left_margin_q26: Q26Pt::from_pt_f32(fallback_left_pt.max(0.0)),
                right_margin_q26: Q26Pt::from_pt_f32(fallback_right_pt.max(0.0)),
                binding_edge_q26: Q26Pt::ZERO,
                creep_adjustment_q26: Q26Pt::ZERO,
            };
        }

        let pages_per_sig = (self.sheets_per_signature.max(1) as usize) * 4;
        let pos_in_sig = page_index % pages_per_sig;
        let dist_from_outer = pos_in_sig.min(pages_per_sig - 1 - pos_in_sig) / 2;
        let creep_pt = (dist_from_outer as f32) * self.creep_per_sheet_pt.max(0.0);
        let creep_q26 = Q26Pt::from_pt_f32(creep_pt);
        let gutter_q26 = Q26Pt::from_pt_f32(self.binding_gutter_pt.max(0.0));
        let inner_total_pt = (self.inner_margin_pt + self.binding_gutter_pt - creep_pt).max(8.0);
        let outer_total_pt = (self.outer_margin_pt + creep_pt).max(8.0);
        let inner_q26 = Q26Pt::from_pt_f32(inner_total_pt);
        let outer_q26 = Q26Pt::from_pt_f32(outer_total_pt);

        match parity {
            PageParity::RectoOdd => ResolvedHorizontalMarginsQ26 {
                parity,
                left_margin_q26: inner_q26,
                right_margin_q26: outer_q26,
                binding_edge_q26: gutter_q26,
                creep_adjustment_q26: creep_q26,
            },
            PageParity::VersoEven => ResolvedHorizontalMarginsQ26 {
                parity,
                left_margin_q26: outer_q26,
                right_margin_q26: inner_q26,
                binding_edge_q26: gutter_q26,
                creep_adjustment_q26: creep_q26,
            },
        }
    }

    pub fn requires_parity_blank_before(
        &self,
        next_page_index: usize,
        section_start: SectionStartKind,
    ) -> bool {
        let parity = PageParity::from_zero_based_page(next_page_index, self.start_on_recto);
        match section_start {
            SectionStartKind::OddPage => parity.is_verso(),
            SectionStartKind::EvenPage => parity.is_recto(),
            SectionStartKind::NextPage | SectionStartKind::ContinuousSamePage => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PageNumberFormat {
    Arabic = 0,
    RomanLower = 1,
    RomanUpper = 2,
    AlphaLower = 3,
    AlphaUpper = 4,
    KoreanGanada = 5,
    KoreanCircled = 6,
    CjkIdeograph = 7,
    PaddedArabic2 = 8,
    PaddedArabic3 = 9,
}

impl PageNumberFormat {
    pub const fn from_u64(v: u64) -> Self {
        match v {
            1 => PageNumberFormat::RomanLower,
            2 => PageNumberFormat::RomanUpper,
            3 => PageNumberFormat::AlphaLower,
            4 => PageNumberFormat::AlphaUpper,
            5 => PageNumberFormat::KoreanGanada,
            6 => PageNumberFormat::KoreanCircled,
            7 => PageNumberFormat::CjkIdeograph,
            8 => PageNumberFormat::PaddedArabic2,
            9 => PageNumberFormat::PaddedArabic3,
            _ => PageNumberFormat::Arabic,
        }
    }

    pub fn format_number(self, number: u32) -> String {
        let n = number.max(1);
        match self {
            PageNumberFormat::Arabic => n.to_string(),
            PageNumberFormat::RomanLower => format_roman(n, false),
            PageNumberFormat::RomanUpper => format_roman(n, true),
            PageNumberFormat::AlphaLower => format_alpha(n, false),
            PageNumberFormat::AlphaUpper => format_alpha(n, true),
            PageNumberFormat::KoreanGanada => format_korean_ganada(n),
            PageNumberFormat::KoreanCircled => format_circled_number(n),
            PageNumberFormat::CjkIdeograph => format_cjk_ideograph(n),
            PageNumberFormat::PaddedArabic2 => format!("{:02}", n),
            PageNumberFormat::PaddedArabic3 => format!("{:03}", n),
        }
    }
}

fn format_roman(mut n: u32, uppercase: bool) -> String {
    if n == 0 {
        return "0".to_string();
    }
    if n > 3999 {
        return n.to_string();
    }
    const PAIRS_UPPER: &[(u32, &str)] = &[
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    const PAIRS_LOWER: &[(u32, &str)] = &[
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ];
    let table = if uppercase { PAIRS_UPPER } else { PAIRS_LOWER };
    let mut out = String::with_capacity(8);
    for &(val, sym) in table {
        while n >= val {
            out.push_str(sym);
            n -= val;
        }
    }
    out
}

fn format_alpha(mut n: u32, uppercase: bool) -> String {
    if n == 0 {
        return "a".to_string();
    }
    let base = if uppercase { b'A' } else { b'a' };
    let mut chars = Vec::with_capacity(4);
    while n > 0 {
        let rem = ((n - 1) % 26) as u8;
        chars.push((base + rem) as char);
        n = (n - 1) / 26;
    }
    chars.iter().rev().collect()
}

fn format_korean_ganada(n: u32) -> String {
    const SYLLABLES: &[char] = &[
        '가', '나', '다', '라', '마', '바', '사', '아', '자', '차', '카', '타', '파', '하',
    ];
    let idx = ((n.saturating_sub(1)) as usize) % SYLLABLES.len();
    let cycle = ((n.saturating_sub(1)) as usize) / SYLLABLES.len();
    let ch = SYLLABLES[idx];
    if cycle == 0 {
        ch.to_string()
    } else {
        format!("{}{}", ch, cycle + 1)
    }
}

fn format_circled_number(n: u32) -> String {
    if (1..=20).contains(&n) {
        if let Some(ch) = char::from_u32(0x2460 + (n - 1)) {
            return ch.to_string();
        }
    }
    format!("({})", n)
}

fn format_cjk_ideograph(n: u32) -> String {
    const DIGITS: &[char] = &['零', '一', '二', '三', '四', '五', '六', '七', '八', '九'];
    if n == 0 {
        return DIGITS[0].to_string();
    }
    if n < 10 {
        return DIGITS[n as usize].to_string();
    }
    if n < 100 {
        let tens = n / 10;
        let ones = n % 10;
        let mut s = String::new();
        if tens > 1 {
            s.push(DIGITS[tens as usize]);
        }
        s.push('十');
        if ones > 0 {
            s.push(DIGITS[ones as usize]);
        }
        return s;
    }
    if n < 1000 {
        let hundreds = n / 100;
        let rem = n % 100;
        let mut s = String::new();
        s.push(DIGITS[hundreds as usize]);
        s.push('百');
        if rem > 0 {
            if rem < 10 {
                s.push(DIGITS[0]);
                s.push(DIGITS[rem as usize]);
            } else {
                let tens = rem / 10;
                let ones = rem % 10;
                s.push(DIGITS[tens as usize]);
                s.push('十');
                if ones > 0 {
                    s.push(DIGITS[ones as usize]);
                }
            }
        }
        return s;
    }
    let mut s = String::new();
    for b in n.to_string().bytes() {
        let d = (b - b'0') as usize;
        s.push(DIGITS[d]);
    }
    s
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageNumberStartMode {
    ContinueFromPrevious,
    RestartAt(u32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SectionPageNumbering {
    pub start_mode: PageNumberStartMode,
    pub format: PageNumberFormat,
    pub section_prefix: String,
    pub include_section_prefix: bool,
    pub count_blank_parity_pages: bool,
}

impl Default for SectionPageNumbering {
    fn default() -> Self {
        Self {
            start_mode: PageNumberStartMode::ContinueFromPrevious,
            format: PageNumberFormat::Arabic,
            section_prefix: String::new(),
            include_section_prefix: false,
            count_blank_parity_pages: true,
        }
    }
}

impl SectionPageNumbering {
    pub fn restart_roman_lower(start: u32) -> Self {
        Self {
            start_mode: PageNumberStartMode::RestartAt(start.max(1)),
            format: PageNumberFormat::RomanLower,
            section_prefix: String::new(),
            include_section_prefix: false,
            count_blank_parity_pages: true,
        }
    }

    pub fn restart_arabic(start: u32) -> Self {
        Self {
            start_mode: PageNumberStartMode::RestartAt(start.max(1)),
            format: PageNumberFormat::Arabic,
            section_prefix: String::new(),
            include_section_prefix: false,
            count_blank_parity_pages: true,
        }
    }

    pub fn format_display_label(&self, logical_number: u32) -> String {
        let core = self.format.format_number(logical_number);
        if self.include_section_prefix && !self.section_prefix.is_empty() {
            format!("{}{}", self.section_prefix, core)
        } else {
            core
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SmartFieldToken {
    Literal(String),
    PageNumber,
    PageCount,
    SectionNumber,
    SectionPageNumber,
    SectionPageCount,
    DocumentTitle,
    SectionName,
    ChapterTitle,
    IsoDate,
    AuthorName,
    CustomProperty(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmartFieldContext {
    pub display_page_label: String,
    pub raw_page_number: u32,
    pub total_pages: u32,
    pub section_number: u32,
    pub section_page_number: u32,
    pub section_page_count: u32,
    pub document_title: String,
    pub section_name: String,
    pub chapter_title: String,
    pub iso_date: String,
    pub author_name: String,
    pub custom_properties: BTreeMap<String, String>,
}

impl Default for SmartFieldContext {
    fn default() -> Self {
        Self {
            display_page_label: "1".to_string(),
            raw_page_number: 1,
            total_pages: 1,
            section_number: 1,
            section_page_number: 1,
            section_page_count: 1,
            document_title: String::new(),
            section_name: "Section 1".to_string(),
            chapter_title: String::new(),
            iso_date: "2026-12-23".to_string(),
            author_name: String::new(),
            custom_properties: BTreeMap::new(),
        }
    }
}

pub fn parse_smart_field_template(template: &str) -> Vec<SmartFieldToken> {
    let mut tokens = Vec::new();
    let mut literal = String::new();
    let bytes = template.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'{' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'{' {
                literal.push('{');
                i += 2;
                continue;
            }
            if let Some(rel_close) = template[i + 1..].find('}') {
                let close_idx = i + 1 + rel_close;
                let key = template[i + 1..close_idx].trim();
                let recognized = match key.to_ascii_lowercase().as_str() {
                    "page" | "page_number" | "#" => Some(SmartFieldToken::PageNumber),
                    "pages" | "page_count" | "total_pages" => Some(SmartFieldToken::PageCount),
                    "section" | "section_number" => Some(SmartFieldToken::SectionNumber),
                    "section_page" | "section_page_number" => {
                        Some(SmartFieldToken::SectionPageNumber)
                    }
                    "section_pages" | "section_page_count" => {
                        Some(SmartFieldToken::SectionPageCount)
                    }
                    "title" | "doc_title" | "document_title" => {
                        Some(SmartFieldToken::DocumentTitle)
                    }
                    "section_name" => Some(SmartFieldToken::SectionName),
                    "chapter" | "chapter_title" => Some(SmartFieldToken::ChapterTitle),
                    "date" | "iso_date" => Some(SmartFieldToken::IsoDate),
                    "author" | "author_name" => Some(SmartFieldToken::AuthorName),
                    other if other.starts_with("prop:") => {
                        Some(SmartFieldToken::CustomProperty(key[5..].trim().to_string()))
                    }
                    _ => None,
                };
                if let Some(tok) = recognized {
                    if !literal.is_empty() {
                        tokens.push(SmartFieldToken::Literal(std::mem::take(&mut literal)));
                    }
                    tokens.push(tok);
                    i = close_idx + 1;
                    continue;
                }
            }
        } else if bytes[i] == b'}' && i + 1 < bytes.len() && bytes[i + 1] == b'}' {
            literal.push('}');
            i += 2;
            continue;
        }

        let ch = template[i..].chars().next().unwrap_or(' ');
        literal.push(ch);
        i += ch.len_utf8();
    }

    if !literal.is_empty() {
        tokens.push(SmartFieldToken::Literal(literal));
    }
    tokens
}

pub fn expand_smart_field_tokens(tokens: &[SmartFieldToken], ctx: &SmartFieldContext) -> String {
    let mut out = String::with_capacity(64);
    for tok in tokens {
        match tok {
            SmartFieldToken::Literal(s) => out.push_str(s),
            SmartFieldToken::PageNumber => out.push_str(&ctx.display_page_label),
            SmartFieldToken::PageCount => out.push_str(&ctx.total_pages.to_string()),
            SmartFieldToken::SectionNumber => out.push_str(&ctx.section_number.to_string()),
            SmartFieldToken::SectionPageNumber => {
                out.push_str(&ctx.section_page_number.to_string());
            }
            SmartFieldToken::SectionPageCount => out.push_str(&ctx.section_page_count.to_string()),
            SmartFieldToken::DocumentTitle => out.push_str(&ctx.document_title),
            SmartFieldToken::SectionName => out.push_str(&ctx.section_name),
            SmartFieldToken::ChapterTitle => out.push_str(&ctx.chapter_title),
            SmartFieldToken::IsoDate => out.push_str(&ctx.iso_date),
            SmartFieldToken::AuthorName => out.push_str(&ctx.author_name),
            SmartFieldToken::CustomProperty(k) => {
                if let Some(v) = ctx.custom_properties.get(k) {
                    out.push_str(v);
                }
            }
        }
    }
    out
}

pub fn expand_smart_field_template(template: &str, ctx: &SmartFieldContext) -> String {
    if !template.contains('{') {
        return template.to_string();
    }
    let tokens = parse_smart_field_template(template);
    expand_smart_field_tokens(&tokens, ctx)
}

#[derive(Debug, Clone, PartialEq)]
pub struct HeaderFooterSlotSpec {
    pub template: String,
    pub font_family: String,
    pub font_size_pt: f32,
    pub bold: bool,
    pub italic: bool,
    pub color: RgbaColor,
}

impl Default for HeaderFooterSlotSpec {
    fn default() -> Self {
        Self {
            template: String::new(),
            font_family: String::new(),
            font_size_pt: 9.0,
            bold: false,
            italic: false,
            color: RgbaColor {
                r: 102,
                g: 102,
                b: 102,
                a: 255,
            },
        }
    }
}

impl HeaderFooterSlotSpec {
    pub fn plain(template: &str) -> Self {
        Self {
            template: template.to_string(),
            ..Self::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.template.trim().is_empty()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct HeaderFooterTriad {
    pub left: HeaderFooterSlotSpec,
    pub center: HeaderFooterSlotSpec,
    pub right: HeaderFooterSlotSpec,
    pub rule_thickness_pt: f32,
    pub rule_color: RgbaColor,
    pub padding_to_body_pt: f32,
}

impl Default for HeaderFooterTriad {
    fn default() -> Self {
        Self {
            left: HeaderFooterSlotSpec::default(),
            center: HeaderFooterSlotSpec::default(),
            right: HeaderFooterSlotSpec::default(),
            rule_thickness_pt: 0.0,
            rule_color: RgbaColor {
                r: 204,
                g: 204,
                b: 204,
                a: 255,
            },
            padding_to_body_pt: 6.0,
        }
    }
}

impl HeaderFooterTriad {
    pub fn from_three_strings(left: &str, center: &str, right: &str) -> Self {
        Self {
            left: HeaderFooterSlotSpec::plain(left),
            center: HeaderFooterSlotSpec::plain(center),
            right: HeaderFooterSlotSpec::plain(right),
            ..Self::default()
        }
    }

    pub fn from_tab_delimited(legacy_str: &str) -> Self {
        if legacy_str.is_empty() {
            return Self::default();
        }
        let mut parts = legacy_str.splitn(3, '\t');
        let first = parts.next().unwrap_or("");
        match (parts.next(), parts.next()) {
            (None, None) => Self::from_three_strings(first, "", ""),
            (Some(second), None) => Self::from_three_strings(first, "", second),
            (Some(second), Some(third)) => Self::from_three_strings(first, second, third),
            (None, Some(_)) => Self::from_three_strings(first, "", ""),
        }
    }

    pub fn to_tab_delimited(&self) -> String {
        if self.is_empty() {
            return String::new();
        }
        if self.center.is_empty() && self.right.is_empty() {
            return self.left.template.clone();
        }
        format!(
            "{}\t{}\t{}",
            self.left.template, self.center.template, self.right.template
        )
    }

    pub fn is_empty(&self) -> bool {
        self.left.is_empty()
            && self.center.is_empty()
            && self.right.is_empty()
            && self.rule_thickness_pt <= 0.0
    }

    pub fn slot_for_alignment(&self, align: TextAlignment) -> &HeaderFooterSlotSpec {
        match align {
            TextAlignment::Center => &self.center,
            TextAlignment::Right => &self.right,
            _ => &self.left,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MasterBorderOrnament {
    None = 0,
    SingleHairline = 1,
    DoubleFrame = 2,
    CornerCropMarks = 3,
    AcademicHeaderFooterRules = 4,
}

impl MasterBorderOrnament {
    pub const fn from_u64(v: u64) -> Self {
        match v {
            1 => MasterBorderOrnament::SingleHairline,
            2 => MasterBorderOrnament::DoubleFrame,
            3 => MasterBorderOrnament::CornerCropMarks,
            4 => MasterBorderOrnament::AcademicHeaderFooterRules,
            _ => MasterBorderOrnament::None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MasterBackgroundWatermark {
    pub fill_top_rgba: Option<RgbaColor>,
    pub fill_bottom_rgba: Option<RgbaColor>,
    pub watermark_text: String,
    pub watermark_font_size_pt: f32,
    pub watermark_angle_deg: f32,
    pub watermark_color: RgbaColor,
    pub border_ornament: MasterBorderOrnament,
    pub border_inset_pt: f32,
    pub border_stroke_pt: f32,
    pub border_color: RgbaColor,
}

impl Default for MasterBackgroundWatermark {
    fn default() -> Self {
        Self {
            fill_top_rgba: None,
            fill_bottom_rgba: None,
            watermark_text: String::new(),
            watermark_font_size_pt: 54.0,
            watermark_angle_deg: -35.0,
            watermark_color: RgbaColor {
                r: 180,
                g: 188,
                b: 198,
                a: 44,
            },
            border_ornament: MasterBorderOrnament::None,
            border_inset_pt: 20.0,
            border_stroke_pt: 0.75,
            border_color: RgbaColor {
                r: 170,
                g: 176,
                b: 184,
                a: 255,
            },
        }
    }
}

impl MasterBackgroundWatermark {
    pub fn confidential_watermark(label: &str) -> Self {
        Self {
            watermark_text: label.to_string(),
            ..Self::default()
        }
    }

    pub fn has_visual_elements(&self) -> bool {
        self.fill_top_rgba.is_some()
            || self.fill_bottom_rgba.is_some()
            || !self.watermark_text.trim().is_empty()
            || self.border_ornament != MasterBorderOrnament::None
    }

    pub fn border_rect_q26(&self, page_w_q26: Q26Pt, page_h_q26: Q26Pt) -> RectQ26 {
        let inset = Q26Pt::from_pt_f32(self.border_inset_pt.max(0.0));
        let x1 = (page_w_q26 - inset).max(inset);
        let y1 = (page_h_q26 - inset).max(inset);
        RectQ26 {
            min_x: inset,
            min_y: inset,
            max_x: x1,
            max_y: y1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MasterCapabilityMask64(pub u64);

impl MasterCapabilityMask64 {
    pub const BIT_ODD_HEADER: u64 = 1 << 0;
    pub const BIT_ODD_FOOTER: u64 = 1 << 1;
    pub const BIT_EVEN_HEADER: u64 = 1 << 2;
    pub const BIT_EVEN_FOOTER: u64 = 1 << 3;
    pub const BIT_FIRST_HEADER: u64 = 1 << 4;
    pub const BIT_FIRST_FOOTER: u64 = 1 << 5;
    pub const BIT_HIDE_FIRST: u64 = 1 << 6;
    pub const BIT_DIFF_LEFT_RIGHT: u64 = 1 << 7;
    pub const BIT_MATCH_PREVIOUS: u64 = 1 << 8;
    pub const BIT_RESTART_NUMBERING: u64 = 1 << 9;
    pub const BIT_WATERMARK: u64 = 1 << 10;
    pub const BIT_BACKGROUND_FILL: u64 = 1 << 11;
    pub const BIT_BORDER_ORNAMENT: u64 = 1 << 12;
    pub const BIT_NEEDS_TOTAL_PAGES_TOKEN: u64 = 1 << 13;
    pub const BIT_NEEDS_CHAPTER_TOKEN: u64 = 1 << 14;

    #[inline]
    pub const fn contains(self, flag: u64) -> bool {
        (self.0 & flag) == flag
    }

    #[inline]
    pub const fn active_feature_count(self) -> u32 {
        self.0.count_ones()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SectionMasterSet {
    pub master_id: ObjectId,
    pub section_id: ObjectId,
    pub name: String,
    pub hide_on_first_page: bool,
    pub different_left_right: bool,
    pub match_previous_section: bool,
    pub odd_recto_header: HeaderFooterTriad,
    pub odd_recto_footer: HeaderFooterTriad,
    pub even_verso_header: HeaderFooterTriad,
    pub even_verso_footer: HeaderFooterTriad,
    pub first_page_header: HeaderFooterTriad,
    pub first_page_footer: HeaderFooterTriad,
    pub numbering: SectionPageNumbering,
    pub background: MasterBackgroundWatermark,
}

impl Default for SectionMasterSet {
    fn default() -> Self {
        Self {
            master_id: ObjectId(15),
            section_id: ObjectId(4),
            name: "기본 섹션 마스터".to_string(),
            hide_on_first_page: false,
            different_left_right: false,
            match_previous_section: false,
            odd_recto_header: HeaderFooterTriad::default(),
            odd_recto_footer: HeaderFooterTriad::default(),
            even_verso_header: HeaderFooterTriad::default(),
            even_verso_footer: HeaderFooterTriad::default(),
            first_page_header: HeaderFooterTriad::default(),
            first_page_footer: HeaderFooterTriad::default(),
            numbering: SectionPageNumbering::default(),
            background: MasterBackgroundWatermark::default(),
        }
    }
}

impl SectionMasterSet {
    pub fn capability_mask(&self) -> MasterCapabilityMask64 {
        let mut bits = 0u64;
        if !self.odd_recto_header.is_empty() {
            bits |= MasterCapabilityMask64::BIT_ODD_HEADER;
        }
        if !self.odd_recto_footer.is_empty() {
            bits |= MasterCapabilityMask64::BIT_ODD_FOOTER;
        }
        if !self.even_verso_header.is_empty() {
            bits |= MasterCapabilityMask64::BIT_EVEN_HEADER;
        }
        if !self.even_verso_footer.is_empty() {
            bits |= MasterCapabilityMask64::BIT_EVEN_FOOTER;
        }
        if !self.first_page_header.is_empty() {
            bits |= MasterCapabilityMask64::BIT_FIRST_HEADER;
        }
        if !self.first_page_footer.is_empty() {
            bits |= MasterCapabilityMask64::BIT_FIRST_FOOTER;
        }
        if self.hide_on_first_page {
            bits |= MasterCapabilityMask64::BIT_HIDE_FIRST;
        }
        if self.different_left_right {
            bits |= MasterCapabilityMask64::BIT_DIFF_LEFT_RIGHT;
        }
        if self.match_previous_section {
            bits |= MasterCapabilityMask64::BIT_MATCH_PREVIOUS;
        }
        if matches!(self.numbering.start_mode, PageNumberStartMode::RestartAt(_)) {
            bits |= MasterCapabilityMask64::BIT_RESTART_NUMBERING;
        }
        if !self.background.watermark_text.trim().is_empty() {
            bits |= MasterCapabilityMask64::BIT_WATERMARK;
        }
        if self.background.fill_top_rgba.is_some() || self.background.fill_bottom_rgba.is_some() {
            bits |= MasterCapabilityMask64::BIT_BACKGROUND_FILL;
        }
        if self.background.border_ornament != MasterBorderOrnament::None {
            bits |= MasterCapabilityMask64::BIT_BORDER_ORNAMENT;
        }

        for triad in [
            &self.odd_recto_header,
            &self.odd_recto_footer,
            &self.even_verso_header,
            &self.even_verso_footer,
            &self.first_page_header,
            &self.first_page_footer,
        ] {
            for slot in [&triad.left, &triad.center, &triad.right] {
                for tok in parse_smart_field_template(&slot.template) {
                    match tok {
                        SmartFieldToken::PageCount | SmartFieldToken::SectionPageCount => {
                            bits |= MasterCapabilityMask64::BIT_NEEDS_TOTAL_PAGES_TOKEN;
                        }
                        SmartFieldToken::ChapterTitle => {
                            bits |= MasterCapabilityMask64::BIT_NEEDS_CHAPTER_TOKEN;
                        }
                        _ => {}
                    }
                }
            }
        }
        MasterCapabilityMask64(bits)
    }

    pub fn select_header_footer_for_page(
        &self,
        is_first_page_of_section: bool,
        parity: PageParity,
        facing_pages_enabled: bool,
    ) -> (Option<&HeaderFooterTriad>, Option<&HeaderFooterTriad>) {
        if is_first_page_of_section {
            if self.hide_on_first_page {
                return (None, None);
            }
            if !self.first_page_header.is_empty() || !self.first_page_footer.is_empty() {
                let hdr = if self.first_page_header.is_empty() {
                    None
                } else {
                    Some(&self.first_page_header)
                };
                let ftr = if self.first_page_footer.is_empty() {
                    None
                } else {
                    Some(&self.first_page_footer)
                };
                return (hdr, ftr);
            }
        }

        let use_even = (self.different_left_right || facing_pages_enabled)
            && parity.is_verso()
            && (!self.even_verso_header.is_empty() || !self.even_verso_footer.is_empty());

        if use_even {
            let hdr = if self.even_verso_header.is_empty() {
                None
            } else {
                Some(&self.even_verso_header)
            };
            let ftr = if self.even_verso_footer.is_empty() {
                None
            } else {
                Some(&self.even_verso_footer)
            };
            (hdr, ftr)
        } else {
            let hdr = if self.odd_recto_header.is_empty() {
                None
            } else {
                Some(&self.odd_recto_header)
            };
            let ftr = if self.odd_recto_footer.is_empty() {
                None
            } else {
                Some(&self.odd_recto_footer)
            };
            (hdr, ftr)
        }
    }
}

fn encode_slot_msg(slot: &HeaderFooterSlotSpec) -> Vec<u8> {
    let mut m = RawMessage::default();
    if !slot.template.is_empty() {
        m.set_str(1, &slot.template);
    }
    if !slot.font_family.is_empty() {
        m.set_str(2, &slot.font_family);
    }
    m.set_f32(3, slot.font_size_pt);
    if slot.bold {
        m.set_bool(4, true);
    }
    if slot.italic {
        m.set_bool(5, true);
    }
    m.set_bytes(6, slot.color.to_tsp_color_bytes());
    m.encode()
}

fn decode_slot_msg(bytes: &[u8]) -> Result<HeaderFooterSlotSpec, WireError> {
    let m = RawMessage::decode(bytes)?;
    let def = HeaderFooterSlotSpec::default();
    let color = m
        .get_bytes(6)
        .and_then(|b| RgbaColor::from_tsp_color_bytes(b).ok())
        .unwrap_or(def.color);
    Ok(HeaderFooterSlotSpec {
        template: m.get_str(1)?.unwrap_or("").to_string(),
        font_family: m.get_str(2)?.unwrap_or("").to_string(),
        font_size_pt: m.get_f32(3).unwrap_or(def.font_size_pt),
        bold: m.get_bool(4).unwrap_or(false),
        italic: m.get_bool(5).unwrap_or(false),
        color,
    })
}

fn encode_triad_msg(triad: &HeaderFooterTriad) -> Vec<u8> {
    let mut m = RawMessage::default();
    m.set_bytes(1, encode_slot_msg(&triad.left));
    m.set_bytes(2, encode_slot_msg(&triad.center));
    m.set_bytes(3, encode_slot_msg(&triad.right));
    if triad.rule_thickness_pt > 0.0 {
        m.set_f32(4, triad.rule_thickness_pt);
    }
    m.set_bytes(5, triad.rule_color.to_tsp_color_bytes());
    m.set_f32(6, triad.padding_to_body_pt);
    m.encode()
}

fn decode_triad_msg(bytes: &[u8]) -> Result<HeaderFooterTriad, WireError> {
    let m = RawMessage::decode(bytes)?;
    let def = HeaderFooterTriad::default();
    let left = match m.get_bytes(1) {
        Some(b) => decode_slot_msg(b)?,
        None => HeaderFooterSlotSpec::default(),
    };
    let center = match m.get_bytes(2) {
        Some(b) => decode_slot_msg(b)?,
        None => HeaderFooterSlotSpec::default(),
    };
    let right = match m.get_bytes(3) {
        Some(b) => decode_slot_msg(b)?,
        None => HeaderFooterSlotSpec::default(),
    };
    let rule_color = m
        .get_bytes(5)
        .and_then(|b| RgbaColor::from_tsp_color_bytes(b).ok())
        .unwrap_or(def.rule_color);
    Ok(HeaderFooterTriad {
        left,
        center,
        right,
        rule_thickness_pt: m.get_f32(4).unwrap_or(0.0),
        rule_color,
        padding_to_body_pt: m.get_f32(6).unwrap_or(def.padding_to_body_pt),
    })
}

fn encode_background_msg(bg: &MasterBackgroundWatermark) -> Vec<u8> {
    let mut m = RawMessage::default();
    if let Some(c) = bg.fill_top_rgba {
        m.set_bytes(1, c.to_tsp_color_bytes());
    }
    if let Some(c) = bg.fill_bottom_rgba {
        m.set_bytes(2, c.to_tsp_color_bytes());
    }
    if !bg.watermark_text.is_empty() {
        m.set_str(3, &bg.watermark_text);
    }
    m.set_f32(4, bg.watermark_font_size_pt);
    m.set_f32(5, bg.watermark_angle_deg);
    m.set_bytes(6, bg.watermark_color.to_tsp_color_bytes());
    m.set_varint(7, bg.border_ornament as u64);
    m.set_f32(8, bg.border_inset_pt);
    m.set_f32(9, bg.border_stroke_pt);
    m.set_bytes(10, bg.border_color.to_tsp_color_bytes());
    m.encode()
}

fn decode_background_msg(bytes: &[u8]) -> Result<MasterBackgroundWatermark, WireError> {
    let m = RawMessage::decode(bytes)?;
    let def = MasterBackgroundWatermark::default();
    Ok(MasterBackgroundWatermark {
        fill_top_rgba: m
            .get_bytes(1)
            .and_then(|b| RgbaColor::from_tsp_color_bytes(b).ok()),
        fill_bottom_rgba: m
            .get_bytes(2)
            .and_then(|b| RgbaColor::from_tsp_color_bytes(b).ok()),
        watermark_text: m.get_str(3)?.unwrap_or("").to_string(),
        watermark_font_size_pt: m.get_f32(4).unwrap_or(def.watermark_font_size_pt),
        watermark_angle_deg: m.get_f32(5).unwrap_or(def.watermark_angle_deg),
        watermark_color: m
            .get_bytes(6)
            .and_then(|b| RgbaColor::from_tsp_color_bytes(b).ok())
            .unwrap_or(def.watermark_color),
        border_ornament: MasterBorderOrnament::from_u64(m.get_varint(7).unwrap_or(0)),
        border_inset_pt: m.get_f32(8).unwrap_or(def.border_inset_pt),
        border_stroke_pt: m.get_f32(9).unwrap_or(def.border_stroke_pt),
        border_color: m
            .get_bytes(10)
            .and_then(|b| RgbaColor::from_tsp_color_bytes(b).ok())
            .unwrap_or(def.border_color),
    })
}

pub fn encode_section_master_object(master: &SectionMasterSet) -> ArchiveObject {
    let mut m = RawMessage::default();
    m.set_bytes(1, encode_reference(master.section_id));
    if !master.name.is_empty() {
        m.set_str(2, &master.name);
    }
    m.set_bool(3, master.hide_on_first_page);
    m.set_bool(4, master.different_left_right);
    m.set_bool(5, master.match_previous_section);
    if !master.odd_recto_header.is_empty() {
        m.set_bytes(10, encode_triad_msg(&master.odd_recto_header));
    }
    if !master.odd_recto_footer.is_empty() {
        m.set_bytes(11, encode_triad_msg(&master.odd_recto_footer));
    }
    if !master.even_verso_header.is_empty() {
        m.set_bytes(12, encode_triad_msg(&master.even_verso_header));
    }
    if !master.even_verso_footer.is_empty() {
        m.set_bytes(13, encode_triad_msg(&master.even_verso_footer));
    }
    if !master.first_page_header.is_empty() {
        m.set_bytes(14, encode_triad_msg(&master.first_page_header));
    }
    if !master.first_page_footer.is_empty() {
        m.set_bytes(15, encode_triad_msg(&master.first_page_footer));
    }

    match master.numbering.start_mode {
        PageNumberStartMode::ContinueFromPrevious => {
            m.set_bool(20, false);
        }
        PageNumberStartMode::RestartAt(start) => {
            m.set_bool(20, true);
            m.set_varint(21, start as u64);
        }
    }
    m.set_varint(22, master.numbering.format as u64);
    if !master.numbering.section_prefix.is_empty() {
        m.set_str(23, &master.numbering.section_prefix);
    }
    m.set_bool(24, master.numbering.include_section_prefix);
    m.set_bool(25, master.numbering.count_blank_parity_pages);

    if master.background.has_visual_elements() {
        m.set_bytes(30, encode_background_msg(&master.background));
    }

    let mut obj = ArchiveObject::new_single(master.master_id, MSG_PAGE_MASTER, vec![1, 0, 5], m);
    obj.set_object_references(vec![master.section_id]);
    obj
}

pub fn decode_section_master_object(
    obj: &ArchiveObject,
) -> Result<Option<SectionMasterSet>, WireError> {
    if !matches!(
        obj.primary_type(),
        Some(MSG_PAGE_MASTER | MSG_PAGE_MASTER_LEGACY)
    ) {
        return Ok(None);
    }
    let m = match obj.primary_message() {
        Some(msg) => msg,
        None => return Ok(None),
    };
    let section_id = m
        .get_bytes(1)
        .and_then(|b| decode_reference(b).ok())
        .unwrap_or(ObjectId(4));
    let name = m.get_str(2)?.unwrap_or("섹션 마스터").to_string();
    let hide_on_first_page = m.get_bool(3).unwrap_or(false);
    let different_left_right = m.get_bool(4).unwrap_or(false);
    let match_previous_section = m.get_bool(5).unwrap_or(false);

    let decode_opt_triad = |tag: u32| -> Result<HeaderFooterTriad, WireError> {
        match m.get_bytes(tag) {
            Some(b) => decode_triad_msg(b),
            None => Ok(HeaderFooterTriad::default()),
        }
    };

    let restart = m.get_bool(20).unwrap_or(false);
    let start_mode = if restart {
        PageNumberStartMode::RestartAt((m.get_varint(21).unwrap_or(1) as u32).max(1))
    } else {
        PageNumberStartMode::ContinueFromPrevious
    };
    let numbering = SectionPageNumbering {
        start_mode,
        format: PageNumberFormat::from_u64(m.get_varint(22).unwrap_or(0)),
        section_prefix: m.get_str(23)?.unwrap_or("").to_string(),
        include_section_prefix: m.get_bool(24).unwrap_or(false),
        count_blank_parity_pages: m.get_bool(25).unwrap_or(true),
    };
    let background = match m.get_bytes(30) {
        Some(b) => decode_background_msg(b)?,
        None => MasterBackgroundWatermark::default(),
    };

    Ok(Some(SectionMasterSet {
        master_id: obj.id,
        section_id,
        name,
        hide_on_first_page,
        different_left_right,
        match_previous_section,
        odd_recto_header: decode_opt_triad(10)?,
        odd_recto_footer: decode_opt_triad(11)?,
        even_verso_header: decode_opt_triad(12)?,
        even_verso_footer: decode_opt_triad(13)?,
        first_page_header: decode_opt_triad(14)?,
        first_page_footer: decode_opt_triad(15)?,
        numbering,
        background,
    }))
}

pub fn encode_facing_pages_fields(settings_msg: &mut RawMessage, spec: &FacingPagesSpec) {
    settings_msg.set_bool(34, spec.enabled);
    if spec.enabled {
        let mut sub = RawMessage::default();
        sub.set_f32(1, spec.inner_margin_pt);
        sub.set_f32(2, spec.outer_margin_pt);
        sub.set_f32(3, spec.binding_gutter_pt);
        sub.set_f32(4, spec.creep_per_sheet_pt);
        sub.set_varint(5, spec.sheets_per_signature as u64);
        sub.set_bool(6, spec.start_on_recto);
        settings_msg.set_bytes(85, sub.encode());
    } else {
        settings_msg.remove_field(85);
    }
}

pub fn decode_facing_pages_fields(
    settings_msg: &RawMessage,
    default_left_pt: f32,
    default_right_pt: f32,
) -> Result<FacingPagesSpec, WireError> {
    if let Some(sub_bytes) = settings_msg.get_bytes(85) {
        let sub = RawMessage::decode(sub_bytes)?;
        let enabled = settings_msg.get_bool(34).unwrap_or(true);
        return Ok(FacingPagesSpec {
            enabled,
            inner_margin_pt: sub.get_f32(1).unwrap_or(default_left_pt),
            outer_margin_pt: sub.get_f32(2).unwrap_or(default_right_pt),
            binding_gutter_pt: sub.get_f32(3).unwrap_or(0.0),
            creep_per_sheet_pt: sub.get_f32(4).unwrap_or(0.0),
            sheets_per_signature: (sub.get_varint(5).unwrap_or(4) as u16).max(1),
            start_on_recto: sub.get_bool(6).unwrap_or(true),
        });
    }
    let has_legacy_footnote_collision =
        settings_msg.get_f32(35).is_some() && settings_msg.get_f32(41).is_some();
    let enabled = if has_legacy_footnote_collision {
        false
    } else {
        settings_msg.get_bool(34).unwrap_or(false)
    };
    Ok(FacingPagesSpec {
        enabled,
        inner_margin_pt: default_left_pt,
        outer_margin_pt: default_right_pt,
        binding_gutter_pt: 0.0,
        creep_per_sheet_pt: 0.0,
        sheets_per_signature: 4,
        start_on_recto: true,
    })
}

/// Decoded canonical `TP.DocumentArchive` (`10000`) metadata fields.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct TpDocumentProperties {
    pub uses_single_header_footer: bool,
    pub page_scale: f32,
    pub lays_out_body_vertically: bool,
    pub orientation: PageOrientation,
    pub printer_id: String,
    pub paper_id: String,
    pub bookmark_storage_id: Option<ObjectId>,
    pub page_template_ids: Vec<ObjectId>,
}

impl Default for TpDocumentProperties {
    fn default() -> Self {
        Self {
            uses_single_header_footer: false,
            page_scale: 1.0,
            lays_out_body_vertically: false,
            orientation: PageOrientation::Portrait,
            printer_id: String::new(),
            paper_id: "iso-a4".to_string(),
            bookmark_storage_id: None,
            page_template_ids: Vec::new(),
        }
    }
}

/// Decodes canonical `TP.DocumentArchive` (`10000`) properties (`f21`, `f38`, `f39`, `f42`, `f43`, `f44`, `f47`, `f48`).
#[doc(hidden)]
pub fn decode_tp_document_properties(
    root_msg: &RawMessage,
    budget: &SecurityBudget,
) -> Result<TpDocumentProperties, ModelError> {
    budget.validate()?;
    let page_scale = root_msg
        .get_f32(38)
        .filter(|v| v.is_finite() && *v > 0.01 && *v <= 100.0)
        .unwrap_or(1.0);
    let lays_out_body_vertically = root_msg.get_bool(39).unwrap_or(false);
    let uses_single_header_footer = root_msg.get_bool(21).unwrap_or(false);
    let orientation = PageOrientation::from_u64(root_msg.get_varint(42).unwrap_or(0));
    let printer_id = root_msg.get_str(43)?.unwrap_or("").to_string();
    let paper_id = root_msg.get_str(44)?.unwrap_or("iso-a4").to_string();
    let bookmark_storage_id = root_msg
        .get_bytes(47)
        .and_then(|b| decode_reference(b).ok());
    let raw_templates = root_msg.get_all_bytes(48);
    budget.check_object_graph_nodes(raw_templates.len())?;
    let mut page_template_ids = Vec::with_capacity(raw_templates.len());
    for rb in raw_templates {
        if let Ok(tid) = decode_reference(rb) {
            if !page_template_ids.contains(&tid) {
                page_template_ids.push(tid);
            }
        }
    }
    Ok(TpDocumentProperties {
        uses_single_header_footer,
        page_scale,
        lays_out_body_vertically,
        orientation,
        printer_id,
        paper_id,
        bookmark_storage_id,
        page_template_ids,
    })
}

/// Decoded canonical `TP.SettingsArchive` (`10012`) document settings fields.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TpSettingsProperties {
    pub has_body: bool,
    pub headers_enabled: bool,
    pub footers_enabled: bool,
    pub hyphenation: bool,
    pub use_ligatures: bool,
    pub document_is_rtl: bool,
    pub decimal_tab: String,
    pub language: String,
    pub hyphenation_language: String,
    pub footnote_gap_pt: u32,
    pub facing_pages: bool,
}

impl Default for TpSettingsProperties {
    fn default() -> Self {
        Self {
            has_body: true,
            headers_enabled: true,
            footers_enabled: true,
            hyphenation: false,
            use_ligatures: false,
            document_is_rtl: false,
            decimal_tab: ".".to_string(),
            language: String::new(),
            hyphenation_language: String::new(),
            footnote_gap_pt: 0,
            facing_pages: false,
        }
    }
}

/// Decodes canonical `TP.SettingsArchive` (`10012`) settings (`f1`, `f2`, `f3`, `f9`, `f10`, `f18`, `f20`, `f21`, `f22`, `f33`, `f34`).
#[doc(hidden)]
pub fn decode_tp_settings_properties(
    settings_msg: &RawMessage,
) -> Result<TpSettingsProperties, WireError> {
    let has_legacy_footnote_collision =
        settings_msg.get_f32(35).is_some() && settings_msg.get_f32(41).is_some();
    let facing_pages = if settings_msg.get_bytes(85).is_some() {
        settings_msg.get_bool(34).unwrap_or(true)
    } else if has_legacy_footnote_collision {
        false
    } else {
        settings_msg.get_bool(34).unwrap_or(false)
    };
    Ok(TpSettingsProperties {
        has_body: settings_msg.get_bool(1).unwrap_or(true),
        headers_enabled: settings_msg.get_bool(2).unwrap_or(true),
        footers_enabled: settings_msg.get_bool(3).unwrap_or(true),
        hyphenation: settings_msg.get_bool(9).unwrap_or(false),
        use_ligatures: settings_msg.get_bool(10).unwrap_or(false),
        document_is_rtl: settings_msg.get_bool(18).unwrap_or(false),
        decimal_tab: settings_msg.get_str(20)?.unwrap_or(".").to_string(),
        language: settings_msg.get_str(21)?.unwrap_or("").to_string(),
        hyphenation_language: settings_msg.get_str(22)?.unwrap_or("").to_string(),
        footnote_gap_pt: settings_msg.get_varint(33).unwrap_or(0).min(1000) as u32,
        facing_pages,
    })
}

/// Decoded native `TP.PageTemplateArchive` (`10017`) master template metadata and drawable references.
#[doc(hidden)]
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct PageTemplateSummary {
    pub template_id: ObjectId,
    pub name: String,
    pub drawable_ids: Vec<ObjectId>,
    pub headers_footers_in_front: bool,
    pub headers_footers_match_previous_page: bool,
    pub background_color: Option<RgbaColor>,
}

/// Decodes a `TSD.FillArchive` color (solid `f1` or direct `TSP.Color`).
fn decode_fill_archive_rgba(fill_bytes: &[u8]) -> Option<RgbaColor> {
    if fill_bytes.is_empty() {
        return None;
    }
    if let Ok(fill_msg) = RawMessage::decode(fill_bytes) {
        if let Some(col_b) = fill_msg.get_bytes(1) {
            if let Ok(c) = RgbaColor::from_tsp_color_bytes(col_b) {
                return Some(c);
            }
        }
    }
    RgbaColor::from_tsp_color_bytes(fill_bytes).ok()
}

/// Decodes master drawable references from `TP.HeaderFooterFragmentArchive` (`10143`) field `3`, bounded by `SecurityBudget`.
#[doc(hidden)]
pub fn decode_header_footer_fragment_drawables(
    frag_obj: &ArchiveObject,
    budget: &SecurityBudget,
) -> Result<Vec<ObjectId>, ModelError> {
    budget.validate()?;
    if frag_obj.primary_type() != Some(MSG_HEADER_FOOTER_FRAGMENT) {
        return Ok(Vec::new());
    }
    let Some(fm) = frag_obj.primary_message() else {
        return Ok(Vec::new());
    };
    let raw_refs = fm.get_all_bytes(3);
    budget.check_object_graph_nodes(raw_refs.len())?;
    let mut out = Vec::with_capacity(raw_refs.len());
    for rb in raw_refs {
        if let Ok(did) = decode_reference(rb) {
            if did.0 != 0 && !out.contains(&did) {
                out.push(did);
            }
        }
    }
    Ok(out)
}

/// Decodes a native `TP.PageTemplateArchive` (`10017`) object (`f1`, `f2`, `f4`, `f5`, `f6`), bounded by `SecurityBudget`.
#[doc(hidden)]
pub fn decode_page_template_object(
    obj: &ArchiveObject,
    budget: &SecurityBudget,
) -> Result<Option<PageTemplateSummary>, ModelError> {
    budget.validate()?;
    if obj.primary_type() != Some(MSG_PAGE_TEMPLATE) {
        return Ok(None);
    }
    let Some(m) = obj.primary_message() else {
        return Ok(None);
    };
    let name = m.get_str(1)?.unwrap_or("").to_string();
    let raw_refs = m.get_all_bytes(2);
    budget.check_object_graph_nodes(raw_refs.len())?;
    let mut drawable_ids = Vec::with_capacity(raw_refs.len());
    for rb in raw_refs {
        if let Ok(did) = decode_reference(rb) {
            if did.0 != 0 && !drawable_ids.contains(&did) {
                drawable_ids.push(did);
            }
        }
    }
    let headers_footers_in_front = m.get_bool(4).unwrap_or(true);
    let headers_footers_match_previous_page = m.get_bool(5).unwrap_or(false);
    let background_color = m.get_bytes(6).and_then(decode_fill_archive_rgba);
    Ok(Some(PageTemplateSummary {
        template_id: obj.id,
        name,
        drawable_ids,
        headers_footers_in_front,
        headers_footers_match_previous_page,
        background_color,
    }))
}

pub fn resolve_section_master_chain(
    section_ids: &[ObjectId],
    explicit_masters: &BTreeMap<ObjectId, SectionMasterSet>,
    fallback_header: &str,
    fallback_footer: &str,
) -> Vec<SectionMasterSet> {
    let mut resolved = Vec::with_capacity(section_ids.len().max(1));
    let base_triad_hdr = HeaderFooterTriad::from_tab_delimited(fallback_header);
    let base_triad_ftr = HeaderFooterTriad::from_tab_delimited(fallback_footer);

    for (idx, &sec_id) in section_ids.iter().enumerate() {
        if let Some(exp) = explicit_masters.get(&sec_id) {
            let mut cur = exp.clone();
            if cur.match_previous_section && idx > 0 {
                let prev: &SectionMasterSet = &resolved[idx - 1];
                if cur.odd_recto_header.is_empty() {
                    cur.odd_recto_header = prev.odd_recto_header.clone();
                }
                if cur.odd_recto_footer.is_empty() {
                    cur.odd_recto_footer = prev.odd_recto_footer.clone();
                }
                if cur.even_verso_header.is_empty() {
                    cur.even_verso_header = prev.even_verso_header.clone();
                }
                if cur.even_verso_footer.is_empty() {
                    cur.even_verso_footer = prev.even_verso_footer.clone();
                }
            }
            resolved.push(cur);
        } else if idx > 0 {
            let mut inherited = resolved[idx - 1].clone();
            inherited.section_id = sec_id;
            inherited.numbering.start_mode = PageNumberStartMode::ContinueFromPrevious;
            resolved.push(inherited);
        } else {
            resolved.push(SectionMasterSet {
                master_id: ObjectId(15),
                section_id: sec_id,
                name: "Section 1 Master".to_string(),
                odd_recto_header: base_triad_hdr.clone(),
                odd_recto_footer: base_triad_ftr.clone(),
                even_verso_header: base_triad_hdr.clone(),
                even_verso_footer: base_triad_ftr.clone(),
                ..SectionMasterSet::default()
            });
        }
    }

    if resolved.is_empty() {
        resolved.push(SectionMasterSet {
            odd_recto_header: base_triad_hdr,
            odd_recto_footer: base_triad_ftr,
            ..SectionMasterSet::default()
        });
    }
    resolved
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_number_formats_cover_roman_alpha_korean_and_cjk() {
        assert_eq!(PageNumberFormat::RomanLower.format_number(4), "iv");
        assert_eq!(PageNumberFormat::RomanUpper.format_number(19), "XIX");
        assert_eq!(PageNumberFormat::AlphaLower.format_number(27), "aa");
        assert_eq!(PageNumberFormat::AlphaUpper.format_number(28), "AB");
        assert_eq!(PageNumberFormat::KoreanGanada.format_number(1), "가");
        assert_eq!(PageNumberFormat::KoreanGanada.format_number(15), "가2");
        assert_eq!(PageNumberFormat::KoreanCircled.format_number(3), "③");
        assert_eq!(PageNumberFormat::CjkIdeograph.format_number(12), "十二");
        assert_eq!(
            PageNumberFormat::CjkIdeograph.format_number(205),
            "二百零五"
        );
        assert_eq!(PageNumberFormat::PaddedArabic3.format_number(7), "007");
    }

    #[test]
    fn facing_pages_mirror_inner_and_outer_margins_with_creep() {
        let mut spec = FacingPagesSpec::mirrored(72.0, 48.0, 12.0);
        spec.creep_per_sheet_pt = 1.5;
        spec.sheets_per_signature = 4;

        let p0 = spec.resolve_horizontal_margins_q26(0, 56.0, 56.0);
        let p1 = spec.resolve_horizontal_margins_q26(1, 56.0, 56.0);
        assert_eq!(p0.parity, PageParity::RectoOdd);
        assert_eq!(p1.parity, PageParity::VersoEven);
        assert_eq!(p0.left_margin_q26, Q26Pt::from_pt_f32(84.0));
        assert_eq!(p0.right_margin_q26, Q26Pt::from_pt_f32(48.0));
        assert_eq!(p1.left_margin_q26, Q26Pt::from_pt_f32(48.0));
        assert_eq!(p1.right_margin_q26, Q26Pt::from_pt_f32(84.0));

        let p6 = spec.resolve_horizontal_margins_q26(6, 56.0, 56.0);
        assert!(p6.creep_adjustment_q26.0 > 0);
        assert!(spec.requires_parity_blank_before(1, SectionStartKind::OddPage));
        assert!(!spec.requires_parity_blank_before(2, SectionStartKind::OddPage));
    }

    #[test]
    fn section_master_wire_roundtrip_and_smart_field_expansion() {
        let mut master = SectionMasterSet {
            master_id: ObjectId(910),
            section_id: ObjectId(44),
            name: "학술 본문 마스터".to_string(),
            hide_on_first_page: true,
            different_left_right: true,
            match_previous_section: false,
            odd_recto_header: HeaderFooterTriad::from_three_strings(
                "{title}",
                "{chapter}",
                "p.{page}/{pages}",
            ),
            odd_recto_footer: HeaderFooterTriad::from_three_strings("{date}", "", "Sec {section}"),
            even_verso_header: HeaderFooterTriad::from_three_strings(
                "p.{page}/{pages}",
                "{title}",
                "{section_name}",
            ),
            even_verso_footer: HeaderFooterTriad::default(),
            first_page_header: HeaderFooterTriad::default(),
            first_page_footer: HeaderFooterTriad::default(),
            numbering: SectionPageNumbering {
                start_mode: PageNumberStartMode::RestartAt(1),
                format: PageNumberFormat::RomanLower,
                section_prefix: "I-".to_string(),
                include_section_prefix: true,
                count_blank_parity_pages: false,
            },
            background: MasterBackgroundWatermark::confidential_watermark("DRAFT"),
        };
        master.background.border_ornament = MasterBorderOrnament::CornerCropMarks;

        let mask = master.capability_mask();
        assert!(mask.contains(MasterCapabilityMask64::BIT_HIDE_FIRST));
        assert!(mask.contains(MasterCapabilityMask64::BIT_DIFF_LEFT_RIGHT));
        assert!(mask.contains(MasterCapabilityMask64::BIT_NEEDS_TOTAL_PAGES_TOKEN));
        assert!(mask.contains(MasterCapabilityMask64::BIT_WATERMARK));

        let obj = encode_section_master_object(&master);
        let decoded = decode_section_master_object(&obj).unwrap().unwrap();
        assert_eq!(decoded, master);

        let ctx = SmartFieldContext {
            document_title: "pgx2 엔진 백서".to_string(),
            chapter_title: "제4장 다중 프레임 조판".to_string(),
            display_page_label: decoded.numbering.format_display_label(3),
            total_pages: 24,
            ..SmartFieldContext::default()
        };
        let rendered = expand_smart_field_template(&decoded.odd_recto_header.right.template, &ctx);
        assert_eq!(rendered, "p.I-iii/24");
    }
}
