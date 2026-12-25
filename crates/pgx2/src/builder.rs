#![forbid(unsafe_code)]

//! Fluent span, table, floating-box, and chart builders for `pgx2`.

use crate::*;

/// Represents `Span` (span) in `builder`.
#[derive(Debug, Clone)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub url: Option<String>,
}

impl Span {
    /// Executes `plain` on `Span`.
    pub fn plain(text: &str) -> Self {
        Self {
            text: text.to_string(),
            bold: false,
            italic: false,
            underline: false,
            url: None,
        }
    }

    /// Executes `bold` on `Span`.
    pub fn bold(text: &str) -> Self {
        Self {
            bold: true,
            ..Self::plain(text)
        }
    }

    /// Executes `link` on `Span`.
    pub fn link(text: &str, url: &str) -> Self {
        Self {
            underline: true,
            url: Some(url.to_string()),
            ..Self::plain(text)
        }
    }
}

/// Represents `TableBuilder` (table builder) in `builder`.
pub struct TableBuilder {
    pub(crate) name: String,
    pub(crate) cols: u32,
    pub(crate) col_widths_pt: Vec<f32>,
    pub(crate) row_height_pt: f32,
    pub(crate) header_rows: u32,
    pub(crate) repeat_header: bool,
    pub(crate) rows: Vec<Vec<TableCell>>,
    pub(crate) merges: Vec<(u32, u32, u16, u16)>,
    pub(crate) ext: TableRichMetadata,
}

impl TableBuilder {
    /// Creates a new `TableBuilder` instance.
    pub fn new(cols: u32) -> Self {
        Self {
            name: "표 1".to_string(),
            cols: cols.max(1),
            col_widths_pt: Vec::new(),
            row_height_pt: 24.0,
            header_rows: 0,
            repeat_header: true,
            rows: Vec::new(),
            merges: Vec::new(),
            ext: TableRichMetadata::default(),
        }
    }

    /// Executes `repeat_header` on `TableBuilder`.
    pub fn repeat_header(&mut self, repeat: bool) -> &mut Self {
        self.repeat_header = repeat;
        self
    }

    /// Executes `header_cols` on `TableBuilder`.
    pub fn header_cols(&mut self, cols: u32) -> &mut Self {
        self.ext.header_cols = cols;
        self
    }

    /// Executes `footer_rows` on `TableBuilder`.
    pub fn footer_rows(&mut self, rows: u32) -> &mut Self {
        self.ext.footer_rows = rows;
        self
    }

    /// Executes `freeze_header_cols` on `TableBuilder`.
    pub fn freeze_header_cols(&mut self, freeze: bool) -> &mut Self {
        self.ext.freeze_header_cols = freeze;
        self
    }

    /// Executes `formula` on `TableBuilder`.
    pub fn formula(&mut self, row: u32, col: u32, formula: &str) -> &mut Self {
        let norm = if formula.trim_start().starts_with('=') {
            formula.trim().to_string()
        } else {
            format!("={}", formula.trim())
        };
        self.ext.formulas.insert((row, col), norm);
        self
    }

    /// Executes `format` on `TableBuilder`.
    pub fn format(&mut self, row: u32, col: u32, fmt: CellDataFormat) -> &mut Self {
        self.ext.formats.insert((row, col), fmt);
        self
    }

    /// Executes `conditional` on `TableBuilder`.
    pub fn conditional(
        &mut self,
        row: u32,
        col: u32,
        rules: ConditionalFormatRuleSet,
    ) -> &mut Self {
        self.ext.cond_rules.insert((row, col), rules);
        self
    }

    /// Executes `borders` on `TableBuilder`.
    pub fn borders(&mut self, row: u32, col: u32, borders: CellBorderBox) -> &mut Self {
        self.ext.borders.insert((row, col), borders);
        self
    }

    /// Executes `merge` on `TableBuilder`.
    pub fn merge(&mut self, row: u32, col: u32, row_span: u16, col_span: u16) -> &mut Self {
        self.merges
            .push((row, col, row_span.max(1), col_span.max(1)));
        self
    }

    /// Executes `name` on `TableBuilder`.
    pub fn name(&mut self, name: &str) -> &mut Self {
        self.name = name.to_string();
        self
    }

    /// Executes `column_widths_pt` on `TableBuilder`.
    pub fn column_widths_pt(&mut self, widths: &[f32]) -> &mut Self {
        self.col_widths_pt = widths.to_vec();
        self
    }

    /// Executes `row_height_pt` on `TableBuilder`.
    pub fn row_height_pt(&mut self, h: f32) -> &mut Self {
        self.row_height_pt = h;
        self
    }

    /// Executes `header_row` on `TableBuilder`.
    pub fn header_row(&mut self, headers: &[(&str, CellAlign)]) -> &mut Self {
        let cells: Vec<TableCell> = headers
            .iter()
            .map(|(s, al)| TableCell::header(s, *al))
            .collect();
        self.rows.push(cells);
        self.header_rows += 1;
        self
    }

    /// Executes `row_cells` on `TableBuilder`.
    pub fn row_cells(&mut self, cells: Vec<TableCell>) -> &mut Self {
        self.rows.push(cells);
        self
    }

    /// Executes `row_strings` on `TableBuilder`.
    pub fn row_strings(&mut self, vals: &[&str]) -> &mut Self {
        let cells = vals.iter().map(|s| TableCell::text(s)).collect();
        self.rows.push(cells);
        self
    }
}

pub(crate) enum BoxParagraphSpec {
    Heading(String),
    Body(String),
}

pub(crate) enum BoxAnchorKind {
    Page(u32),
    TextAnchoredHere,
}

/// Represents `FloatingBoxBuilder` (floating box builder) in `builder`.
pub struct FloatingBoxBuilder {
    pub(crate) anchor_kind: BoxAnchorKind,
    pub(crate) x_pt: f32,
    pub(crate) y_pt: f32,
    pub(crate) width_pt: f32,
    pub(crate) height_pt: f32,
    pub(crate) corner_radius_pt: f32,
    pub(crate) padding_pt: [f32; 4],
    pub(crate) fill_color: Option<RgbaColor>,
    pub(crate) stroke_color: Option<RgbaColor>,
    pub(crate) stroke_width_pt: f32,
    pub(crate) has_shadow: bool,
    pub(crate) wrap_mode: TextWrapMode,
    pub(crate) vertical_align: VerticalTextAlign,
    pub(crate) internal_columns: ColumnLayoutSpec,
    pub(crate) z_order: u32,
    pub(crate) paragraphs: Vec<BoxParagraphSpec>,
}

impl Default for FloatingBoxBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl FloatingBoxBuilder {
    /// Creates a new `FloatingBoxBuilder` instance.
    pub fn new() -> Self {
        Self {
            anchor_kind: BoxAnchorKind::Page(0),
            x_pt: 210.0,
            y_pt: 180.0,
            width_pt: 175.0,
            height_pt: 105.0,
            corner_radius_pt: 6.0,
            padding_pt: [11.0, 9.0, 11.0, 9.0],
            fill_color: Some(RgbaColor {
                r: 254,
                g: 252,
                b: 232,
                a: 255,
            }),
            stroke_color: Some(RgbaColor {
                r: 30,
                g: 58,
                b: 95,
                a: 255,
            }),
            stroke_width_pt: 1.0,
            has_shadow: true,
            wrap_mode: TextWrapMode::AroundBoundingBox { margin_pt: 10.0 },
            vertical_align: VerticalTextAlign::Top,
            internal_columns: ColumnLayoutSpec::single(),
            z_order: 1,
            paragraphs: Vec::new(),
        }
    }

    /// Executes `page` on `FloatingBoxBuilder`.
    pub fn page(&mut self, page_index: u32) -> &mut Self {
        self.anchor_kind = BoxAnchorKind::Page(page_index);
        self
    }

    /// Executes `text_anchored_here` on `FloatingBoxBuilder`.
    pub fn text_anchored_here(&mut self) -> &mut Self {
        self.anchor_kind = BoxAnchorKind::TextAnchoredHere;
        self
    }

    /// Executes `rect_pt` on `FloatingBoxBuilder`.
    pub fn rect_pt(&mut self, x: f32, y: f32, width: f32, height: f32) -> &mut Self {
        self.x_pt = x;
        self.y_pt = y;
        self.width_pt = width.max(24.0);
        self.height_pt = height.max(18.0);
        self
    }

    /// Executes `corner_radius_pt` on `FloatingBoxBuilder`.
    pub fn corner_radius_pt(&mut self, r: f32) -> &mut Self {
        self.corner_radius_pt = r.max(0.0);
        self
    }

    /// Executes `padding_pt` on `FloatingBoxBuilder`.
    pub fn padding_pt(&mut self, left: f32, top: f32, right: f32, bottom: f32) -> &mut Self {
        self.padding_pt = [left, top, right, bottom];
        self
    }

    /// Executes `fill_rgba` on `FloatingBoxBuilder`.
    pub fn fill_rgba(&mut self, r: u8, g: u8, b: u8, a: u8) -> &mut Self {
        self.fill_color = Some(RgbaColor { r, g, b, a });
        self
    }

    /// Executes `no_fill` on `FloatingBoxBuilder`.
    pub fn no_fill(&mut self) -> &mut Self {
        self.fill_color = None;
        self
    }

    /// Executes `stroke_rgba` on `FloatingBoxBuilder`.
    pub fn stroke_rgba(&mut self, r: u8, g: u8, b: u8, a: u8, width_pt: f32) -> &mut Self {
        self.stroke_color = Some(RgbaColor { r, g, b, a });
        self.stroke_width_pt = width_pt.max(0.5);
        self
    }

    /// Executes `no_stroke` on `FloatingBoxBuilder`.
    pub fn no_stroke(&mut self) -> &mut Self {
        self.stroke_color = None;
        self.stroke_width_pt = 0.0;
        self
    }

    /// Executes `shadow` on `FloatingBoxBuilder`.
    pub fn shadow(&mut self, enabled: bool) -> &mut Self {
        self.has_shadow = enabled;
        self
    }

    /// Executes `wrap_around` on `FloatingBoxBuilder`.
    pub fn wrap_around(&mut self, margin_pt: f32) -> &mut Self {
        self.wrap_mode = TextWrapMode::AroundBoundingBox { margin_pt };
        self
    }

    /// Executes `wrap_contour` on `FloatingBoxBuilder`.
    pub fn wrap_contour(&mut self, margin_pt: f32) -> &mut Self {
        self.wrap_mode = TextWrapMode::AroundContour { margin_pt };
        self
    }

    /// Executes `wrap_alpha` on `FloatingBoxBuilder`.
    pub fn wrap_alpha(&mut self, margin_pt: f32, alpha_threshold: u8) -> &mut Self {
        self.wrap_mode = TextWrapMode::AroundAlphaChannel {
            margin_pt,
            alpha_threshold,
        };
        self
    }

    /// Executes `wrap_above_below` on `FloatingBoxBuilder`.
    pub fn wrap_above_below(&mut self, margin_pt: f32) -> &mut Self {
        self.wrap_mode = TextWrapMode::AboveAndBelow { margin_pt };
        self
    }

    /// Executes `wrap_none_overlay` on `FloatingBoxBuilder`.
    pub fn wrap_none_overlay(&mut self) -> &mut Self {
        self.wrap_mode = TextWrapMode::NoneOverlay;
        self
    }

    /// Executes `vertical_align` on `FloatingBoxBuilder`.
    pub fn vertical_align(&mut self, align: VerticalTextAlign) -> &mut Self {
        self.vertical_align = align;
        self
    }

    /// Executes `internal_columns` on `FloatingBoxBuilder`.
    pub fn internal_columns(&mut self, count: u32, gap_pt: f32) -> &mut Self {
        self.internal_columns = ColumnLayoutSpec::equal(count, gap_pt);
        self
    }

    /// Executes `z_order` on `FloatingBoxBuilder`.
    pub fn z_order(&mut self, z: u32) -> &mut Self {
        self.z_order = z;
        self
    }

    /// Executes `heading` on `FloatingBoxBuilder`.
    pub fn heading(&mut self, text: &str) -> &mut Self {
        self.paragraphs
            .push(BoxParagraphSpec::Heading(text.to_string()));
        self
    }

    /// Executes `paragraph` on `FloatingBoxBuilder`.
    pub fn paragraph(&mut self, text: &str) -> &mut Self {
        self.paragraphs
            .push(BoxParagraphSpec::Body(text.to_string()));
        self
    }
}

pub(crate) enum StagedBlock {
    StyledParagraph {
        text: String,
        style_id: ObjectId,
        alignment: Option<TextAlignment>,
    },
    RichParagraph {
        spans: Vec<Span>,
        style_id: ObjectId,
    },
    ListItems {
        kind: ListKind,
        start_number: Option<u32>,
        level: u32,
        items: Vec<String>,
    },
    Callout {
        title: String,
        body: String,
    },
    Table(TableBuilder),
    Image {
        file_name: String,
        bytes: Vec<u8>,
        width_pt: f32,
        height_pt: f32,
    },
    FootnotedParagraph {
        prefix: String,
        note_text: String,
        suffix: String,
        alignment: TextAlignment,
    },
    SectionBreak {
        name: String,
        start_kind: SectionStartKind,
        columns: ColumnLayoutSpec,
        show_rule: bool,
    },
    FloatingTextBox(FloatingBoxBuilder),
    Drawable {
        node: DrawableNode,
        extra_media: Option<(String, Vec<u8>)>,
    },
    Chart(ChartBuilder),
    Equation {
        latex: String,
        font_size_pt: f32,
        display_mode: bool,
        color_rgba: u32,
    },
    InlineEquationParagraph {
        prefix: String,
        latex: String,
        suffix: String,
        font_size_pt: f32,
    },
}

/// Represents `ChartBuilder` (chart builder) in `builder`.
pub struct ChartBuilder {
    pub spec: ChartSpec,
    pub(crate) floating_page: Option<(u32, f32, f32)>,
    pub(crate) z_order: u32,
}

impl ChartBuilder {
    /// Creates a new `ChartBuilder` instance.
    pub fn new(title: &str, kind: ChartKind, width_pt: f32, height_pt: f32) -> Self {
        Self {
            spec: ChartSpec::new(title, kind, width_pt, height_pt),
            floating_page: None,
            z_order: 2,
        }
    }

    /// Executes `subtitle` on `ChartBuilder`.
    pub fn subtitle(&mut self, sub: &str) -> &mut Self {
        self.spec.subtitle = sub.to_string();
        self
    }

    /// Executes `palette` on `ChartBuilder`.
    pub fn palette(&mut self, palette: ChartPalette) -> &mut Self {
        self.spec.palette = palette;
        self
    }

    /// Executes `legend` on `ChartBuilder`.
    pub fn legend(&mut self, placement: LegendPlacement) -> &mut Self {
        self.spec.legend = placement;
        self
    }

    /// Executes `categories` on `ChartBuilder`.
    pub fn categories(&mut self, cats: &[&str]) -> &mut Self {
        self.spec.categories = cats.iter().map(|s| (*s).to_string()).collect();
        self
    }

    /// Executes `bind_categories` on `ChartBuilder`.
    pub fn bind_categories(&mut self, qualified_a1: &str) -> &mut Self {
        self.spec.category_binding = SheetCellSpan::parse_qualified_a1(qualified_a1);
        self
    }

    /// Executes `primary_y_format` on `ChartBuilder`.
    pub fn primary_y_format(&mut self, prefix: &str, suffix: &str, decimals: u8) -> &mut Self {
        self.spec.primary_y_axis.value_prefix = prefix.to_string();
        self.spec.primary_y_axis.value_suffix = suffix.to_string();
        self.spec.primary_y_axis.decimals = decimals;
        self
    }

    /// Executes `secondary_y_format` on `ChartBuilder`.
    pub fn secondary_y_format(&mut self, prefix: &str, suffix: &str, decimals: u8) -> &mut Self {
        self.spec.secondary_y_axis.value_prefix = prefix.to_string();
        self.spec.secondary_y_axis.value_suffix = suffix.to_string();
        self.spec.secondary_y_axis.decimals = decimals;
        self
    }

    /// Executes `add_series` on `ChartBuilder`.
    pub fn add_series(&mut self, series: ChartSeries) -> &mut Self {
        self.spec.series.push(series);
        self
    }

    /// Executes `series_values` on `ChartBuilder`.
    pub fn series_values(&mut self, name: &str, values: &[f64]) -> &mut Self {
        self.spec
            .series
            .push(ChartSeries::new(name, values.to_vec()));
        self
    }

    /// Executes `z_order` on `ChartBuilder`.
    pub fn z_order(&mut self, z: u32) -> &mut Self {
        self.z_order = z;
        self
    }
}
