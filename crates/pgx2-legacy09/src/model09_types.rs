#![forbid(unsafe_code)]

//! Data model types for legacy `'09` XML `.pages` documents.

use pgx2_model::{
    CellAlign, CellValue, ColumnLayoutSpec, HeaderFooterTriad, LineSpacingMode, ListKind,
    PageNumberFormat, RgbaColor, SectionStartKind, TabStopAlignment, TextAlignment,
    TextCapitalization, TextWrapMode, VerticalTextAlign,
};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Pages09Metadata {
    pub title: String,
    pub author: String,
    pub keywords: String,
    pub comment: String,
    pub copyright: String,
    pub creation_date: String,
    pub modified_date: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pages09PrintInfo {
    pub page_width_pt: f32,
    pub page_height_pt: f32,
    pub page_scale: f32,
    pub top_margin_pt: f32,
    pub bottom_margin_pt: f32,
    pub left_margin_pt: f32,
    pub right_margin_pt: f32,
    pub header_margin_pt: f32,
    pub footer_margin_pt: f32,
}

impl Default for Pages09PrintInfo {
    fn default() -> Self {
        Self {
            page_width_pt: 595.28,
            page_height_pt: 841.89,
            page_scale: 1.0,
            top_margin_pt: 56.69,
            bottom_margin_pt: 56.69,
            left_margin_pt: 56.69,
            right_margin_pt: 56.69,
            header_margin_pt: 28.35,
            footer_margin_pt: 28.35,
        }
    }
}

#[doc(hidden)]
#[derive(Debug, Clone, PartialEq)]
pub struct Pages09TabStop {
    pub position_pt: f32,
    pub alignment: TabStopAlignment,
    pub leader: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Pages09ParaStyle {
    pub id: String,
    pub ident: String,
    pub name: String,
    pub parent_ident: Option<String>,
    pub font_name: Option<String>,
    pub font_size_pt: Option<f32>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub alignment: Option<TextAlignment>,
    pub space_before_pt: Option<f32>,
    pub space_after_pt: Option<f32>,
    pub first_line_indent_pt: Option<f32>,
    pub left_indent_pt: Option<f32>,
    pub keep_with_next: bool,
    pub page_break_before: bool,
    pub outline_level: Option<u8>,
    pub is_callout: bool,
    pub list_style_ref: Option<String>,
    pub font_color: Option<RgbaColor>,
    pub line_spacing: Option<f32>,
    #[doc(hidden)]
    pub line_spacing_mode: Option<LineSpacingMode>,
    #[doc(hidden)]
    pub paragraph_fill: Option<RgbaColor>,
    #[doc(hidden)]
    pub right_indent_pt: Option<f32>,
    #[doc(hidden)]
    pub tabs: Vec<Pages09TabStop>,
    #[doc(hidden)]
    pub border_sides: Option<u8>,
    #[doc(hidden)]
    pub border_width_pt: Option<f32>,
    #[doc(hidden)]
    pub border_color: Option<RgbaColor>,
    #[doc(hidden)]
    pub border_offset_pt: Option<f32>,
    #[doc(hidden)]
    pub widow_control: Option<bool>,
    #[doc(hidden)]
    pub clear_paragraph_fill: bool,
    #[doc(hidden)]
    pub clear_paragraph_borders: bool,
    #[doc(hidden)]
    pub clear_tabs: bool,
    #[doc(hidden)]
    pub clear_list_style: bool,
    #[doc(hidden)]
    pub clear_line_spacing: bool,
    #[doc(hidden)]
    pub clear_font_color: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Pages09CharStyle {
    pub id: String,
    pub ident: String,
    pub name: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethru: bool,
    pub superscript: bool,
    #[doc(hidden)]
    pub subscript: bool,
    pub font_name: Option<String>,
    pub font_size_pt: Option<f32>,
    pub color: Option<RgbaColor>,
    #[doc(hidden)]
    pub background_color: Option<RgbaColor>,
    #[doc(hidden)]
    pub capitalization: TextCapitalization,
    #[doc(hidden)]
    pub tracking: Option<f32>,
    #[doc(hidden)]
    pub baseline_shift_pt: Option<f32>,
}

#[doc(hidden)]
#[derive(Debug, Clone, PartialEq)]
pub struct Pages09SectionStyle {
    pub id: String,
    pub ident: String,
    pub name: String,
    pub parent_ident: Option<String>,
    pub start_kind: Option<SectionStartKind>,
    pub inherit_previous_hf: bool,
    pub first_page_different: bool,
    pub left_right_different: bool,
    pub page_number_restart: bool,
    pub page_number_start: u32,
    pub page_number_format: Option<PageNumberFormat>,
    pub first_header_name: Option<String>,
    pub first_footer_name: Option<String>,
    pub odd_header_name: Option<String>,
    pub odd_footer_name: Option<String>,
    pub even_header_name: Option<String>,
    pub even_footer_name: Option<String>,
}

impl Default for Pages09SectionStyle {
    fn default() -> Self {
        Self {
            id: String::new(),
            ident: String::new(),
            name: String::new(),
            parent_ident: None,
            start_kind: None,
            inherit_previous_hf: true,
            first_page_different: false,
            left_right_different: false,
            page_number_restart: false,
            page_number_start: 1,
            page_number_format: None,
            first_header_name: None,
            first_footer_name: None,
            odd_header_name: None,
            odd_footer_name: None,
            even_header_name: None,
            even_footer_name: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pages09LayoutStyle {
    pub id: String,
    pub ident: String,
    #[doc(hidden)]
    pub parent_ident: Option<String>,
    pub columns: ColumnLayoutSpec,
    pub show_column_rule: bool,
    pub continuous: bool,
    pub padding_pt: [f32; 4],
    pub vertical_align: VerticalTextAlign,
    #[doc(hidden)]
    pub has_explicit_padding: bool,
    #[doc(hidden)]
    pub has_explicit_vertical_align: bool,
}

impl Default for Pages09LayoutStyle {
    fn default() -> Self {
        Self {
            id: String::new(),
            ident: String::new(),
            parent_ident: None,
            columns: ColumnLayoutSpec::single(),
            show_column_rule: false,
            continuous: true,
            padding_pt: [4.0, 4.0, 4.0, 4.0],
            vertical_align: VerticalTextAlign::Top,
            has_explicit_padding: false,
            has_explicit_vertical_align: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pages09ListStyle {
    pub id: String,
    pub ident: String,
    pub kind: ListKind,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pages09GraphicStyle {
    pub id: String,
    pub ident: String,
    pub parent_ident: Option<String>,
    pub fill_color: Option<RgbaColor>,
    pub stroke_color: Option<RgbaColor>,
    pub stroke_width_pt: f32,
    pub has_shadow: bool,
    pub opacity: f32,
    pub wrap_mode: TextWrapMode,
    pub has_tail_arrow: bool,
}

impl Default for Pages09GraphicStyle {
    fn default() -> Self {
        Self {
            id: String::new(),
            ident: String::new(),
            parent_ident: None,
            fill_color: None,
            stroke_color: None,
            stroke_width_pt: 0.0,
            has_shadow: false,
            opacity: 1.0,
            wrap_mode: TextWrapMode::AroundBoundingBox { margin_pt: 12.0 },
            has_tail_arrow: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pages09Cell {
    pub value: CellValue,
    pub align: CellAlign,
    pub is_header: bool,
    pub bold: bool,
    #[doc(hidden)]
    pub row_span: u16,
    #[doc(hidden)]
    pub col_span: u16,
    #[doc(hidden)]
    pub bg_rgba: Option<u32>,
    #[doc(hidden)]
    pub explicit_left: bool,
    #[doc(hidden)]
    pub formula: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pages09Table {
    pub attachment_id: String,
    pub name: String,
    pub rows: u32,
    pub cols: u32,
    pub header_rows: u32,
    #[doc(hidden)]
    pub header_cols: u32,
    #[doc(hidden)]
    pub footer_rows: u32,
    pub col_widths_pt: Vec<f32>,
    #[doc(hidden)]
    pub row_heights_pt: Vec<f32>,
    pub default_row_height_pt: f32,
    pub cells: BTreeMap<(u32, u32), Pages09Cell>,
    #[doc(hidden)]
    pub borders: BTreeMap<(u32, u32), pgx2_model::CellBorderBox>,
    pub floating_pos_pt: Option<(u32, f32, f32)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pages09InlineImage {
    pub attachment_id: String,
    pub file_path: String,
    pub display_name: String,
    pub width_pt: f32,
    pub height_pt: f32,
    pub floating_pos_pt: Option<(u32, f32, f32)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pages09Chart {
    pub attachment_id: String,
    pub page_index: Option<u32>,
    pub x_pt: f32,
    pub y_pt: f32,
    pub z_order: u32,
    pub spec: pgx2_chart::ChartSpec,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pages09Equation {
    pub attachment_id: String,
    pub page_index: Option<u32>,
    pub x_pt: f32,
    pub y_pt: f32,
    pub latex_source: String,
    pub mathml: String,
    pub display_mode: bool,
    pub font_size_pt: f32,
    pub color_rgba: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pages09FloatingShape {
    pub id: String,
    pub page_index: u32,
    pub x_pt: f32,
    pub y_pt: f32,
    pub width_pt: f32,
    pub height_pt: f32,
    pub angle_deg: f32,
    pub corner_radius_pt: f32,
    pub bezier_path: Option<String>,
    pub graphic_style_ref: Option<String>,
    pub layout_style_ref: Option<String>,
    pub paragraphs: Vec<Pages09Paragraph>,
    pub z_order: u32,
    pub text_anchored_attachment_id: Option<String>,
    pub linked_thread_id: Option<u32>,
    pub linked_order_in_thread: Option<u32>,
    #[doc(hidden)]
    pub max_attachment_scale_x: Option<f32>,
    #[doc(hidden)]
    pub max_attachment_scale_y: Option<f32>,
    #[doc(hidden)]
    pub is_master: bool,
    #[doc(hidden)]
    pub is_background_master: bool,
    #[doc(hidden)]
    pub master_section_ref: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pages09Footnote {
    pub index: u32,
    pub mark: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pages09Annotation {
    pub target_id: String,
    pub text: String,
    pub author: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pages09HeaderFooterMaster {
    pub odd_header: HeaderFooterTriad,
    pub even_header: HeaderFooterTriad,
    pub first_header: HeaderFooterTriad,
    pub odd_footer: HeaderFooterTriad,
    pub even_footer: HeaderFooterTriad,
    pub first_footer: HeaderFooterTriad,
    pub page_number_format: PageNumberFormat,
    pub first_page_different: bool,
    pub left_right_different: bool,
    pub(crate) right_tab_pt: Option<f32>,
}

impl Default for Pages09HeaderFooterMaster {
    fn default() -> Self {
        Self {
            odd_header: HeaderFooterTriad::default(),
            even_header: HeaderFooterTriad::default(),
            first_header: HeaderFooterTriad::default(),
            odd_footer: HeaderFooterTriad::default(),
            even_footer: HeaderFooterTriad::default(),
            first_footer: HeaderFooterTriad::default(),
            page_number_format: PageNumberFormat::Arabic,
            first_page_different: false,
            left_right_different: false,
            right_tab_pt: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Pages09Inline {
    Text(String),
    Span {
        style_ref: String,
        text: String,
    },
    AnnotationField {
        target_id: String,
        inlines: Vec<Pages09Inline>,
    },
    Tab,
    SoftLineBreak,
    PageBreak,
    SectionBreak,
    LayoutBreak,
    Hyperlink {
        href: String,
        style_ref: Option<String>,
        text: String,
    },
    FootnoteRef {
        index: u32,
        autonumber: bool,
    },
    DateTimeField {
        format: String,
        display_text: String,
    },
    PageNumberField {
        cached_value: u32,
    },
    PageCountField {
        cached_value: u32,
    },
    Bookmark {
        name: String,
        text: String,
    },
    AttachmentRef {
        attachment_id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Pages09Paragraph {
    pub style_ref: String,
    pub list_level: Option<u32>,
    pub restart_list: bool,
    pub inlines: Vec<Pages09Inline>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Pages09LayoutBlock {
    pub style_ref: String,
    pub paragraphs: Vec<Pages09Paragraph>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pages09Section {
    pub name: String,
    pub style_ref: String,
    pub start_kind: SectionStartKind,
    pub layouts: Vec<Pages09LayoutBlock>,
}

#[derive(Debug, Clone, PartialEq, Default)]
#[non_exhaustive]
pub struct Pages09Document {
    pub version: String,
    pub metadata: Pages09Metadata,
    pub print_info: Pages09PrintInfo,
    pub header_text: String,
    pub footer_text: String,
    pub header_footer_master: Pages09HeaderFooterMaster,
    #[doc(hidden)]
    pub named_headers: BTreeMap<String, HeaderFooterTriad>,
    #[doc(hidden)]
    pub named_footers: BTreeMap<String, HeaderFooterTriad>,
    #[doc(hidden)]
    pub named_hf_number_formats: BTreeMap<String, PageNumberFormat>,
    pub annotations: Vec<Pages09Annotation>,
    pub annotations_visible: bool,
    pub para_styles: BTreeMap<String, Pages09ParaStyle>,
    pub char_styles: BTreeMap<String, Pages09CharStyle>,
    pub layout_styles: BTreeMap<String, Pages09LayoutStyle>,
    pub list_styles: BTreeMap<String, Pages09ListStyle>,
    pub graphic_styles: BTreeMap<String, Pages09GraphicStyle>,
    #[doc(hidden)]
    pub section_styles: BTreeMap<String, Pages09SectionStyle>,
    pub tables: BTreeMap<String, Pages09Table>,
    pub floating_tables: Vec<Pages09Table>,
    pub inline_images: BTreeMap<String, Pages09InlineImage>,
    pub floating_images: Vec<Pages09InlineImage>,
    pub charts: BTreeMap<String, Pages09Chart>,
    pub floating_charts: Vec<Pages09Chart>,
    pub equations: BTreeMap<String, Pages09Equation>,
    pub floating_shapes: Vec<Pages09FloatingShape>,
    #[doc(hidden)]
    pub master_shapes: Vec<Pages09FloatingShape>,
    #[doc(hidden)]
    pub master_images: Vec<Pages09InlineImage>,
    pub footnotes: Vec<Pages09Footnote>,
    pub sections: Vec<Pages09Section>,
    pub media_assets: BTreeMap<String, Vec<u8>>,
    pub page_layout_mode: bool,
    pub canvas_page_count: u32,
    pub facing_pages: bool,
    pub facing_inner_margin_pt: Option<f32>,
    pub facing_outer_margin_pt: Option<f32>,
    pub binding_gutter_pt: f32,
}

impl Pages09Document {
    pub fn resolve_para_style(&self, key: &str) -> Option<&Pages09ParaStyle> {
        self.para_styles.get(key).or_else(|| {
            self.para_styles
                .values()
                .find(|s| s.ident == key || s.name == key)
        })
    }

    pub fn resolve_char_style(&self, key: &str) -> Option<&Pages09CharStyle> {
        self.char_styles.get(key).or_else(|| {
            self.char_styles
                .values()
                .find(|s| s.ident == key || s.name == key)
        })
    }

    pub fn resolve_layout_style(&self, key: &str) -> Option<&Pages09LayoutStyle> {
        self.layout_styles
            .get(key)
            .or_else(|| self.layout_styles.values().find(|s| s.ident == key))
    }

    pub fn resolve_list_style(&self, key: &str) -> Option<&Pages09ListStyle> {
        self.list_styles
            .get(key)
            .or_else(|| self.list_styles.values().find(|s| s.ident == key))
    }

    pub fn resolve_graphic_style(&self, key: &str) -> Option<&Pages09GraphicStyle> {
        self.graphic_styles
            .get(key)
            .or_else(|| self.graphic_styles.values().find(|s| s.ident == key))
    }

    #[doc(hidden)]
    pub fn resolve_section_style(&self, key: &str) -> Option<&Pages09SectionStyle> {
        self.section_styles.get(key).or_else(|| {
            self.section_styles
                .values()
                .find(|s| s.ident == key || s.name == key)
        })
    }
}
