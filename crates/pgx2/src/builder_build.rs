#![forbid(unsafe_code)]

//! `DocumentBuilder` staging and `.pages` archive synthesis.

use crate::builder::*;
use crate::*;

pub struct DocumentBuilder {
    setup: PageSetup,
    #[cfg(feature = "layout")]
    layout_cfg: LayoutConfig,
    initial_columns: Option<(ColumnLayoutSpec, bool)>,
    blocks: Vec<StagedBlock>,
}

impl DocumentBuilder {
    pub fn a4_korean() -> Self {
        Self {
            setup: PageSetup::default(),
            #[cfg(feature = "layout")]
            layout_cfg: LayoutConfig::default(),
            initial_columns: None,
            blocks: Vec::new(),
        }
    }

    pub fn margins_pt(mut self, left: f32, right: f32, top: f32, bottom: f32) -> Self {
        self.setup.left_margin_pt = left;
        self.setup.right_margin_pt = right;
        self.setup.top_margin_pt = top;
        self.setup.bottom_margin_pt = bottom;
        self
    }

    pub fn header_footer(mut self, header: &str, footer: &str) -> Self {
        self.setup.header_text = header.to_string();
        self.setup.footer_text = footer.to_string();
        self
    }

    #[cfg(feature = "layout")]
    pub fn system_korean_fonts(mut self, regular_ttc: &Path, bold_ttc: &Path) -> Self {
        if let Ok(reg) = OpenTypeMetrics::load_path(regular_ttc, "KR") {
            self.layout_cfg.regular_font = Some(reg);
        }
        if let Ok(bld) = OpenTypeMetrics::load_path(bold_ttc, "KR") {
            self.layout_cfg.bold_font = Some(bld);
        }
        let budget = SecurityBudget::strict_default();
        if let Ok(sf) = FontFace::load_preferred_face(regular_ttc, "Regular", &budget) {
            self.layout_cfg.shaping_face = Some(sf);
        }
        if let Ok(bf) = FontFace::load_preferred_face(bold_ttc, "Bold", &budget) {
            self.layout_cfg.bold_shaping_face = Some(bf);
        }
        self
    }

    #[cfg(feature = "layout")]
    pub fn shaping_font(mut self, face: FontFace) -> Self {
        self.layout_cfg.shaping_face = Some(face);
        self
    }

    #[cfg(feature = "layout")]
    pub fn shaping_font_pair(mut self, regular: FontFace, bold: FontFace) -> Self {
        self.layout_cfg.shaping_face = Some(regular);
        self.layout_cfg.bold_shaping_face = Some(bold);
        self
    }

    #[cfg(feature = "layout")]
    pub fn system_font_registry(mut self) -> Self {
        let budget = SecurityBudget::strict_default();
        let reg = FontRegistry::with_system_defaults(&budget);
        if let Some(f0) = reg.face(0).cloned() {
            if self.layout_cfg.shaping_face.is_none() {
                self.layout_cfg.shaping_face = Some(f0);
            }
        }
        self.layout_cfg.font_registry = Some(reg);
        self
    }

    #[cfg(feature = "layout")]
    #[doc(hidden)]
    pub fn opentype_features(mut self, features: OpenTypeFeatureSet) -> Self {
        self.layout_cfg.opentype_features = features;
        self
    }

    #[cfg(feature = "layout")]
    pub fn writing_mode(mut self, mode: WritingMode) -> Self {
        self.layout_cfg.writing_mode = mode;
        if mode.is_vertical() {
            self.layout_cfg.opentype_features = OpenTypeFeatureSet::standard_vertical();
        }
        self
    }

    #[cfg(feature = "layout")]
    pub fn vector_glyph_outlines(mut self, enabled: bool) -> Self {
        self.layout_cfg.glyph_render_mode = if enabled {
            GlyphRenderMode::VectorOutlinePaths
        } else {
            GlyphRenderMode::NativeSvgText
        };
        self
    }

    #[cfg(feature = "layout")]
    pub fn knuth_plass_optimal_breaks(mut self, enabled: bool) -> Self {
        self.layout_cfg.use_knuth_plass = enabled;
        self
    }

    pub fn columns(mut self, count: u32, gap_pt: f32) -> Self {
        self.initial_columns = Some((ColumnLayoutSpec::equal(count, gap_pt), false));
        self
    }

    pub fn columns_with_rule(mut self, count: u32, gap_pt: f32, show_rule: bool) -> Self {
        self.initial_columns = Some((ColumnLayoutSpec::equal(count, gap_pt), show_rule));
        self
    }

    pub fn custom_columns(mut self, widths_pt: &[f32], gaps_pt: &[f32], show_rule: bool) -> Self {
        self.initial_columns = Some((
            ColumnLayoutSpec::NonEqual {
                widths_pt: widths_pt.to_vec(),
                gaps_pt: gaps_pt.to_vec(),
            },
            show_rule,
        ));
        self
    }

    #[doc(hidden)]
    pub fn section_break_columns(
        mut self,
        name: &str,
        start_kind: SectionStartKind,
        count: u32,
        gap_pt: f32,
        show_rule: bool,
    ) -> Self {
        self.blocks.push(StagedBlock::SectionBreak {
            name: name.to_string(),
            start_kind,
            columns: ColumnLayoutSpec::equal(count, gap_pt),
            show_rule,
        });
        self
    }

    #[doc(hidden)]
    pub fn section_break_custom_columns(
        mut self,
        name: &str,
        start_kind: SectionStartKind,
        widths_pt: &[f32],
        gaps_pt: &[f32],
        show_rule: bool,
    ) -> Self {
        self.blocks.push(StagedBlock::SectionBreak {
            name: name.to_string(),
            start_kind,
            columns: ColumnLayoutSpec::NonEqual {
                widths_pt: widths_pt.to_vec(),
                gaps_pt: gaps_pt.to_vec(),
            },
            show_rule,
        });
        self
    }

    pub fn floating_text_box<F>(mut self, f: F) -> Self
    where
        F: FnOnce(&mut FloatingBoxBuilder),
    {
        let mut fb = FloatingBoxBuilder::new();
        f(&mut fb);
        self.blocks.push(StagedBlock::FloatingTextBox(fb));
        self
    }

    #[doc(hidden)]
    pub fn drawable_node(mut self, node: DrawableNode) -> Self {
        self.blocks.push(StagedBlock::Drawable {
            node,
            extra_media: None,
        });
        self
    }

    #[allow(clippy::too_many_arguments)]
    #[doc(hidden)]
    pub fn floating_preset_shape(
        mut self,
        page_index: u32,
        preset: ParametricPresetSpec,
        x_pt: f32,
        y_pt: f32,
        width_pt: f32,
        height_pt: f32,
        rotation_deg: f32,
        style: DrawableGraphicStyle,
        wrap: DrawableWrapSpec,
        caption: &str,
    ) -> Self {
        let node = DrawableNode::new(
            ObjectId(0),
            DrawableTransformSpec::from_xywh(x_pt, y_pt, width_pt, height_pt)
                .with_rotation(rotation_deg),
            DrawableContent::VectorShape {
                path_source: VectorPathSource::Preset(preset),
                text_caption: caption.to_string(),
            },
        )
        .with_page_and_z(page_index, (self.blocks.len() as u32) + 1)
        .with_style(style)
        .with_wrap(wrap)
        .with_accessibility_description(preset.kind.canonical_name());
        self.blocks.push(StagedBlock::Drawable {
            node,
            extra_media: None,
        });
        self
    }

    #[allow(clippy::too_many_arguments)]
    #[doc(hidden)]
    pub fn floating_masked_image(
        mut self,
        page_index: u32,
        file_name: &str,
        bytes: Vec<u8>,
        x_pt: f32,
        y_pt: f32,
        width_pt: f32,
        height_pt: f32,
        mask: Option<ImageMaskSpec>,
        wrap: DrawableWrapSpec,
    ) -> Self {
        let mut media = RasterMediaSpec::new(file_name, 0);
        media.mask = mask;
        let node = DrawableNode::new(
            ObjectId(0),
            DrawableTransformSpec::from_xywh(x_pt, y_pt, width_pt, height_pt),
            DrawableContent::RasterMedia(media),
        )
        .with_page_and_z(page_index, (self.blocks.len() as u32) + 1)
        .with_style(DrawableGraphicStyle::pages_image_frame())
        .with_wrap(wrap)
        .with_accessibility_description(file_name);
        self.blocks.push(StagedBlock::Drawable {
            node,
            extra_media: Some((file_name.to_string(), bytes)),
        });
        self
    }

    pub fn heading1(mut self, text: &str) -> Self {
        self.blocks.push(StagedBlock::StyledParagraph {
            text: text.to_string(),
            style_id: ObjectId(102),
            alignment: None,
        });
        self
    }

    pub fn heading2(mut self, text: &str) -> Self {
        self.blocks.push(StagedBlock::StyledParagraph {
            text: text.to_string(),
            style_id: ObjectId(103),
            alignment: None,
        });
        self
    }

    pub fn paragraph(mut self, text: &str) -> Self {
        self.blocks.push(StagedBlock::StyledParagraph {
            text: text.to_string(),
            style_id: ObjectId(101),
            alignment: None,
        });
        self
    }

    pub fn paragraph_justified(mut self, text: &str) -> Self {
        self.blocks.push(StagedBlock::StyledParagraph {
            text: text.to_string(),
            style_id: ObjectId(101),
            alignment: Some(TextAlignment::Justified),
        });
        self
    }

    pub fn rich_paragraph(mut self, spans: Vec<Span>) -> Self {
        self.blocks.push(StagedBlock::RichParagraph {
            spans,
            style_id: ObjectId(101),
        });
        self
    }

    pub fn bullet_list(mut self, items: &[&str]) -> Self {
        self.blocks.push(StagedBlock::ListItems {
            kind: ListKind::Bullet,
            start_number: None,
            level: 0,
            items: items.iter().map(|s| s.to_string()).collect(),
        });
        self
    }

    pub fn numbered_list(mut self, start_at: u32, items: &[&str]) -> Self {
        self.blocks.push(StagedBlock::ListItems {
            kind: ListKind::Numbered,
            start_number: Some(start_at),
            level: 0,
            items: items.iter().map(|s| s.to_string()).collect(),
        });
        self
    }

    pub fn callout(mut self, title: &str, body: &str) -> Self {
        self.blocks.push(StagedBlock::Callout {
            title: title.to_string(),
            body: body.to_string(),
        });
        self
    }

    pub fn table<F>(mut self, cols: u32, f: F) -> Self
    where
        F: FnOnce(&mut TableBuilder),
    {
        let mut tb = TableBuilder::new(cols);
        f(&mut tb);
        self.blocks.push(StagedBlock::Table(tb));
        self
    }

    #[cfg(feature = "chart")]
    pub fn chart<F>(
        mut self,
        title: &str,
        kind: ChartKind,
        width_pt: f32,
        height_pt: f32,
        f: F,
    ) -> Self
    where
        F: FnOnce(&mut ChartBuilder),
    {
        let mut cb = ChartBuilder::new(title, kind, width_pt, height_pt);
        f(&mut cb);
        self.blocks.push(StagedBlock::Chart(cb));
        self
    }

    #[cfg(feature = "chart")]
    #[allow(clippy::too_many_arguments)]
    pub fn floating_chart<F>(
        mut self,
        page_index: u32,
        x_pt: f32,
        y_pt: f32,
        title: &str,
        kind: ChartKind,
        width_pt: f32,
        height_pt: f32,
        f: F,
    ) -> Self
    where
        F: FnOnce(&mut ChartBuilder),
    {
        let mut cb = ChartBuilder::new(title, kind, width_pt, height_pt);
        cb.floating_page = Some((page_index, x_pt, y_pt));
        f(&mut cb);
        self.blocks.push(StagedBlock::Chart(cb));
        self
    }

    #[cfg(feature = "equation")]
    pub fn display_equation(mut self, latex: &str, font_size_pt: f32) -> Self {
        self.blocks.push(StagedBlock::Equation {
            latex: latex.to_string(),
            font_size_pt,
            display_mode: true,
            color_rgba: 0x0F17_2AFF,
        });
        self
    }

    #[cfg(feature = "equation")]
    pub fn inline_equation(mut self, latex: &str, font_size_pt: f32) -> Self {
        self.blocks.push(StagedBlock::Equation {
            latex: latex.to_string(),
            font_size_pt,
            display_mode: false,
            color_rgba: 0x0F17_2AFF,
        });
        self
    }

    #[cfg(feature = "equation")]
    pub fn paragraph_with_inline_equation(
        mut self,
        prefix: &str,
        latex: &str,
        suffix: &str,
        font_size_pt: f32,
    ) -> Self {
        self.blocks.push(StagedBlock::InlineEquationParagraph {
            prefix: prefix.to_string(),
            latex: latex.to_string(),
            suffix: suffix.to_string(),
            font_size_pt,
        });
        self
    }

    pub fn inline_image(
        mut self,
        file_name: &str,
        bytes: Vec<u8>,
        width_pt: f32,
        height_pt: f32,
    ) -> Self {
        self.blocks.push(StagedBlock::Image {
            file_name: file_name.to_string(),
            bytes,
            width_pt,
            height_pt,
        });
        self
    }

    pub fn paragraph_with_footnote(
        mut self,
        prefix: &str,
        note_text: &str,
        suffix: &str,
        alignment: TextAlignment,
    ) -> Self {
        self.blocks.push(StagedBlock::FootnotedParagraph {
            prefix: prefix.to_string(),
            note_text: note_text.to_string(),
            suffix: suffix.to_string(),
            alignment,
        });
        self
    }

    pub fn build_editor(self) -> Result<Editor, Pgx2Diagnostic> {
        let mut doc = PagesDocument::new_with_setup("", self.setup)?;
        let mut snap = doc.read_body_snapshot()?;
        snap.text.clear();
        snap.para_runs.clear();

        if let Some((init_cols, show_rule)) = self.initial_columns {
            let cid = doc.create_column_style("InitialColumns", true, &init_cols, show_rule)?;
            snap.column_runs = vec![StyleRun {
                utf16_index: 0,
                style_id: Some(cid),
            }];
        }

        let box_heading_style_id = {
            let sid = doc.allocate_object_id()?;
            let sobj = pgx2_model::build_paragraph_style_full(
                sid,
                doc.stylesheet_id,
                "BoxHeading",
                "",
                Some(ObjectId(103)),
                true,
                TextAlignment::Left,
                false,
                false,
                false,
                0.0,
                0.0,
                0.0,
                3.0,
                10.5,
                true,
            );
            doc.upsert_stylesheet_style(sobj)?;
            sid
        };
        let box_body_style_id = {
            let sid = doc.allocate_object_id()?;
            let sobj = pgx2_model::build_paragraph_style_full(
                sid,
                doc.stylesheet_id,
                "BoxBody",
                "",
                Some(ObjectId(101)),
                true,
                TextAlignment::Left,
                false,
                false,
                false,
                0.0,
                0.0,
                0.0,
                3.0,
                9.5,
                false,
            );
            doc.upsert_stylesheet_style(sobj)?;
            sid
        };

        let mut u16_pos = 0u32;
        let mut first = true;
        let mut pending_section_start: Option<(ObjectId, ObjectId)> = None;

        let push_sep = |text: &mut String,
                        pos: &mut u32,
                        is_first: &mut bool,
                        sec_runs: &mut Vec<StyleRun>,
                        col_runs: &mut Vec<StyleRun>,
                        pending: &mut Option<(ObjectId, ObjectId)>| {
            if !*is_first {
                text.push('\n');
                *pos += 1;
            }
            *is_first = false;
            if let Some((sec_id, col_id)) = pending.take() {
                sec_runs.push(StyleRun {
                    utf16_index: *pos,
                    style_id: Some(sec_id),
                });
                col_runs.push(StyleRun {
                    utf16_index: *pos,
                    style_id: Some(col_id),
                });
            }
        };

        for blk in self.blocks {
            match blk {
                StagedBlock::SectionBreak {
                    name,
                    start_kind,
                    columns,
                    show_rule,
                } => {
                    push_sep(
                        &mut snap.text,
                        &mut u16_pos,
                        &mut first,
                        &mut snap.section_runs,
                        &mut snap.column_runs,
                        &mut pending_section_start,
                    );
                    snap.para_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(ObjectId(101)),
                    });
                    snap.list_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: None,
                    });
                    snap.text.push(SECTION_BREAK_CHAR);
                    u16_pos += 1;
                    let sec_id = doc.create_section(&name, start_kind)?;
                    let cont = start_kind == SectionStartKind::ContinuousSamePage;
                    let col_id = doc.create_column_style(&name, cont, &columns, show_rule)?;
                    pending_section_start = Some((sec_id, col_id));
                }
                StagedBlock::FloatingTextBox(fb) => {
                    let shape_id = doc.allocate_object_id()?;
                    let storage_id = doc.allocate_object_id()?;
                    let style_id = doc.allocate_object_id()?;

                    let mut box_text = String::new();
                    let mut box_para_runs = Vec::new();
                    let mut box_u16 = 0u32;
                    for (idx, p) in fb.paragraphs.iter().enumerate() {
                        if idx > 0 {
                            box_text.push('\n');
                            box_u16 += 1;
                        }
                        match p {
                            BoxParagraphSpec::Heading(t) => {
                                box_para_runs.push(StyleRun {
                                    utf16_index: box_u16,
                                    style_id: Some(box_heading_style_id),
                                });
                                box_text.push_str(t);
                                box_u16 += t.encode_utf16().count() as u32;
                            }
                            BoxParagraphSpec::Body(t) => {
                                box_para_runs.push(StyleRun {
                                    utf16_index: box_u16,
                                    style_id: Some(box_body_style_id),
                                });
                                box_text.push_str(t);
                                box_u16 += t.encode_utf16().count() as u32;
                            }
                        }
                    }

                    let anchor = match fb.anchor_kind {
                        BoxAnchorKind::Page(p) => ShapeAnchor::PageFloating { page_index: p },
                        BoxAnchorKind::TextAnchoredHere => {
                            push_sep(
                                &mut snap.text,
                                &mut u16_pos,
                                &mut first,
                                &mut snap.section_runs,
                                &mut snap.column_runs,
                                &mut pending_section_start,
                            );
                            snap.para_runs.push(StyleRun {
                                utf16_index: u16_pos,
                                style_id: Some(ObjectId(101)),
                            });
                            snap.list_runs.push(StyleRun {
                                utf16_index: u16_pos,
                                style_id: None,
                            });
                            let att_id = doc.allocate_object_id()?;
                            let anchor_u16 = u16_pos;
                            snap.attachment_runs.push(StyleRun {
                                utf16_index: anchor_u16,
                                style_id: Some(att_id),
                            });
                            snap.text.push(OBJECT_REPLACEMENT_CHAR);
                            u16_pos += 1;
                            ShapeAnchor::TextAnchored {
                                attachment_id: att_id,
                                anchor_utf16: anchor_u16,
                            }
                        }
                    };

                    let shape = FloatingShape {
                        shape_id,
                        style_id: Some(style_id),
                        storage_id,
                        anchor,
                        x_pt: fb.x_pt,
                        y_pt: fb.y_pt,
                        width_pt: fb.width_pt,
                        height_pt: fb.height_pt,
                        corner_radius_pt: fb.corner_radius_pt,
                        padding_pt: fb.padding_pt,
                        fill_color: fb.fill_color,
                        stroke_color: fb.stroke_color,
                        stroke_width_pt: fb.stroke_width_pt,
                        has_shadow: fb.has_shadow,
                        wrap_mode: fb.wrap_mode,
                        vertical_align: fb.vertical_align,
                        internal_columns: fb.internal_columns,
                        z_order: fb.z_order,
                        text: box_text,
                        para_runs: box_para_runs,
                        char_runs: Vec::new(),
                        bezier_path: None,
                        tail_arrow: false,
                    };
                    doc.register_floating_shape(&shape)?;
                }
                StagedBlock::Drawable {
                    mut node,
                    extra_media,
                } => {
                    if node.id.0 == 0 {
                        node.id = doc.allocate_object_id()?;
                    }
                    if let Some((fname, raw)) = extra_media {
                        let did = doc.register_media_asset(&fname, raw)?;
                        if let DrawableContent::RasterMedia(ref mut rm) = node.content {
                            rm.data_id = did;
                        }
                    }
                    doc.upsert_drawable_node(node)?;
                }
                StagedBlock::StyledParagraph {
                    text,
                    style_id,
                    alignment,
                } => {
                    push_sep(
                        &mut snap.text,
                        &mut u16_pos,
                        &mut first,
                        &mut snap.section_runs,
                        &mut snap.column_runs,
                        &mut pending_section_start,
                    );
                    let sid = match alignment {
                        Some(al) => doc.synthesize_alignment_variation(style_id, al)?,
                        None => style_id,
                    };
                    snap.para_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(sid),
                    });
                    snap.list_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: None,
                    });
                    snap.text.push_str(&text);
                    u16_pos += text.encode_utf16().count() as u32;
                }
                StagedBlock::RichParagraph { spans, style_id } => {
                    push_sep(
                        &mut snap.text,
                        &mut u16_pos,
                        &mut first,
                        &mut snap.section_runs,
                        &mut snap.column_runs,
                        &mut pending_section_start,
                    );
                    snap.para_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(style_id),
                    });
                    snap.list_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: None,
                    });
                    for sp in spans {
                        let sp_len = sp.text.encode_utf16().count() as u32;
                        if sp.bold || sp.italic || sp.underline {
                            let cid = doc.allocate_object_id()?;
                            let cobj = pgx2_model::build_character_style_object(
                                cid,
                                doc.stylesheet_id,
                                &CharacterStyleSummary {
                                    id: cid,
                                    bold: sp.bold,
                                    italic: sp.italic,
                                    underline: sp.underline,
                                    color: if sp.url.is_some() {
                                        Some(RgbaColor::ACCENT_BLUE)
                                    } else {
                                        None
                                    },
                                    ..CharacterStyleSummary::default()
                                },
                            );
                            doc.upsert_stylesheet_style(cobj)?;
                            snap.char_runs.push(StyleRun {
                                utf16_index: u16_pos,
                                style_id: Some(cid),
                            });
                        } else {
                            snap.char_runs.push(StyleRun {
                                utf16_index: u16_pos,
                                style_id: None,
                            });
                        }
                        if let Some(url) = sp.url {
                            let lid = doc.allocate_object_id()?;
                            let lobj = build_hyperlink_object(lid, &url, sp_len);
                            doc.upsert_document_objects(vec![lobj])?;
                            if snap.smartfield_runs.is_empty() && u16_pos > 0 {
                                snap.smartfield_runs.push(StyleRun {
                                    utf16_index: 0,
                                    style_id: None,
                                });
                            }
                            snap.smartfield_runs.push(StyleRun {
                                utf16_index: u16_pos,
                                style_id: Some(lid),
                            });
                            snap.smartfield_runs.push(StyleRun {
                                utf16_index: u16_pos + sp_len,
                                style_id: None,
                            });
                        }
                        snap.text.push_str(&sp.text);
                        u16_pos += sp_len;
                    }
                    snap.char_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: None,
                    });
                }
                StagedBlock::ListItems {
                    kind,
                    start_number,
                    level,
                    items,
                } => {
                    let list_sid = match kind {
                        ListKind::Bullet => ObjectId(105),
                        ListKind::Numbered => ObjectId(106),
                        ListKind::None => ObjectId(105),
                    };
                    for (idx, item) in items.iter().enumerate() {
                        push_sep(
                            &mut snap.text,
                            &mut u16_pos,
                            &mut first,
                            &mut snap.section_runs,
                            &mut snap.column_runs,
                            &mut pending_section_start,
                        );
                        snap.para_runs.push(StyleRun {
                            utf16_index: u16_pos,
                            style_id: Some(ObjectId(101)),
                        });
                        snap.list_runs.push(StyleRun {
                            utf16_index: u16_pos,
                            style_id: Some(list_sid),
                        });
                        snap.para_data.push(ParaDataEntry {
                            utf16_index: u16_pos,
                            first: level,
                            second: 0,
                        });
                        if idx == 0 {
                            if let Some(st) = start_number {
                                snap.para_starts.push(ParaDataEntry {
                                    utf16_index: u16_pos,
                                    first: st,
                                    second: 0,
                                });
                            }
                        } else if idx == 1 && start_number.is_some() {
                            snap.para_starts.push(ParaDataEntry {
                                utf16_index: u16_pos,
                                first: 0,
                                second: 0,
                            });
                        }
                        snap.text.push_str(item);
                        u16_pos += item.encode_utf16().count() as u32;
                    }
                }
                StagedBlock::Callout { title, body } => {
                    push_sep(
                        &mut snap.text,
                        &mut u16_pos,
                        &mut first,
                        &mut snap.section_runs,
                        &mut snap.column_runs,
                        &mut pending_section_start,
                    );
                    snap.para_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(ObjectId(104)),
                    });
                    snap.list_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: None,
                    });
                    let combined = format!("[{}] {}", title, body);
                    snap.text.push_str(&combined);
                    u16_pos += combined.encode_utf16().count() as u32;
                }
                StagedBlock::Table(tb) => {
                    push_sep(
                        &mut snap.text,
                        &mut u16_pos,
                        &mut first,
                        &mut snap.section_runs,
                        &mut snap.column_runs,
                        &mut pending_section_start,
                    );
                    snap.para_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(ObjectId(101)),
                    });
                    snap.list_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: None,
                    });
                    let att_id = doc.allocate_object_id()?;
                    let info_id = doc.allocate_object_id()?;
                    let model_id = doc.allocate_object_id()?;
                    let tile_id = doc.allocate_object_id()?;
                    let str_id = doc.allocate_object_id()?;

                    let col_widths = if tb.col_widths_pt.is_empty() {
                        let avail = doc.page_setup()?.page_width_pt
                            - doc.page_setup()?.left_margin_pt
                            - doc.page_setup()?.right_margin_pt;
                        vec![avail / (tb.cols as f32); tb.cols as usize]
                    } else {
                        tb.col_widths_pt
                    };
                    let mut cells_map = BTreeMap::new();
                    for (ri, rvec) in tb.rows.iter().enumerate() {
                        for (ci, c) in rvec.iter().enumerate() {
                            cells_map.insert((ri as u32, ci as u32), c.clone());
                        }
                    }
                    let mut total_rows = tb.rows.len() as u32;
                    for &(mr, mc, rs, cs) in &tb.merges {
                        if mc < tb.cols {
                            total_rows = total_rows.max(mr.saturating_add(rs as u32));
                            let ent = cells_map.entry((mr, mc)).or_default();
                            ent.row_span = rs;
                            ent.col_span = cs;
                        }
                    }
                    for &(fr, fc) in tb.ext.formulas.keys() {
                        if fc < tb.cols {
                            total_rows = total_rows.max(fr.saturating_add(1));
                            cells_map.entry((fr, fc)).or_default();
                        }
                    }
                    let mut ptbl = PagesTable::new(
                        att_id, info_id, model_id, tile_id, str_id, u16_pos, tb.name, total_rows,
                        tb.cols,
                    );
                    ptbl.header_rows = tb.header_rows;
                    ptbl.repeat_header_rows = tb.repeat_header;
                    ptbl.col_widths_pt = col_widths;
                    ptbl.default_row_height_pt = tb.row_height_pt;
                    ptbl.cells = cells_map;
                    ptbl.ext = tb.ext;
                    let objs = encode_table_archive_objects(&ptbl);
                    doc.upsert_document_objects(objs)?;
                    snap.attachment_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(att_id),
                    });
                    snap.text.push(OBJECT_REPLACEMENT_CHAR);
                    u16_pos += 1;
                }
                StagedBlock::Image {
                    file_name,
                    bytes,
                    width_pt,
                    height_pt,
                } => {
                    push_sep(
                        &mut snap.text,
                        &mut u16_pos,
                        &mut first,
                        &mut snap.section_runs,
                        &mut snap.column_runs,
                        &mut pending_section_start,
                    );
                    snap.para_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(ObjectId(101)),
                    });
                    snap.list_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: None,
                    });
                    let data_id = doc.register_media_asset(&file_name, bytes)?;
                    let att_id = doc.allocate_object_id()?;
                    let img_id = doc.allocate_object_id()?;
                    let img = InlineImage {
                        attachment_id: att_id,
                        image_id: img_id,
                        data_id,
                        anchor_utf16: u16_pos,
                        file_name,
                        width_pt,
                        height_pt,
                    };
                    let (a_obj, i_obj) = build_inline_image_objects(&img);
                    doc.upsert_document_objects(vec![a_obj, i_obj])?;
                    snap.attachment_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(att_id),
                    });
                    snap.text.push(OBJECT_REPLACEMENT_CHAR);
                    u16_pos += 1;
                }
                StagedBlock::FootnotedParagraph {
                    prefix,
                    note_text,
                    suffix,
                    alignment,
                } => {
                    push_sep(
                        &mut snap.text,
                        &mut u16_pos,
                        &mut first,
                        &mut snap.section_runs,
                        &mut snap.column_runs,
                        &mut pending_section_start,
                    );
                    let sid = doc.synthesize_alignment_variation(ObjectId(101), alignment)?;
                    snap.para_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(sid),
                    });
                    snap.list_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: None,
                    });
                    snap.text.push_str(&prefix);
                    u16_pos += prefix.encode_utf16().count() as u32;

                    let fn_att = doc.allocate_object_id()?;
                    let fn_st = doc.allocate_object_id()?;
                    let fn_mark_id = doc.allocate_object_id()?;
                    let marked_note = format!("{} {}", OBJECT_REPLACEMENT_CHAR, note_text);
                    let (fa, mut fs) =
                        build_footnote_objects(fn_att, fn_st, doc.stylesheet_id, &marked_note);
                    if let Some(m) = fs.primary_message_mut() {
                        m.set_bytes(
                            9,
                            pgx2_model::encode_object_attribute_table(&[StyleRun {
                                utf16_index: 0,
                                style_id: Some(fn_mark_id),
                            }]),
                        );
                    }
                    let mut fs_refs = vec![doc.stylesheet_id];
                    if doc.stylesheet_id == ObjectId(100) {
                        fs_refs.push(ObjectId(101));
                        fs_refs.push(ObjectId(108));
                    }
                    fs_refs.push(fn_mark_id);
                    fs.set_object_references(fs_refs);
                    let mut mark_msg = pgx2_wire::RawMessage::default();
                    mark_msg.set_bytes(1, Vec::new());
                    mark_msg.set_varint(2, 2);
                    let fn_mark = pgx2_wire::ArchiveObject::new_single(
                        fn_mark_id,
                        pgx2_model::MSG_NUMBER_ATTACHMENT,
                        vec![1, 0, 5],
                        mark_msg,
                    );
                    doc.upsert_document_objects(vec![fa, fs, fn_mark])?;
                    snap.footnote_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(fn_att),
                    });
                    snap.text.push(OBJECT_REPLACEMENT_CHAR);
                    u16_pos += 1;

                    snap.text.push_str(&suffix);
                    u16_pos += suffix.encode_utf16().count() as u32;
                }
                #[cfg(feature = "chart")]
                StagedBlock::Chart(cb) => {
                    let chart_id = doc.allocate_object_id()?;
                    let (anchor, x_pt, y_pt) = match cb.floating_page {
                        Some((pidx, fx, fy)) => {
                            (ShapeAnchor::PageFloating { page_index: pidx }, fx, fy)
                        }
                        None => {
                            push_sep(
                                &mut snap.text,
                                &mut u16_pos,
                                &mut first,
                                &mut snap.section_runs,
                                &mut snap.column_runs,
                                &mut pending_section_start,
                            );
                            snap.para_runs.push(StyleRun {
                                utf16_index: u16_pos,
                                style_id: Some(ObjectId(101)),
                            });
                            snap.list_runs.push(StyleRun {
                                utf16_index: u16_pos,
                                style_id: None,
                            });
                            let att_id = doc.allocate_object_id()?;
                            let anchor_u16 = u16_pos;
                            snap.attachment_runs.push(StyleRun {
                                utf16_index: anchor_u16,
                                style_id: Some(att_id),
                            });
                            snap.text.push(OBJECT_REPLACEMENT_CHAR);
                            u16_pos += 1;
                            (
                                ShapeAnchor::TextAnchored {
                                    attachment_id: att_id,
                                    anchor_utf16: anchor_u16,
                                },
                                0.0,
                                0.0,
                            )
                        }
                    };
                    doc.upsert_chart(&PagesChart::new(
                        chart_id, anchor, x_pt, y_pt, cb.z_order, cb.spec,
                    ))?;
                }
                #[cfg(feature = "equation")]
                StagedBlock::Equation {
                    latex,
                    font_size_pt,
                    display_mode,
                    color_rgba,
                } => {
                    push_sep(
                        &mut snap.text,
                        &mut u16_pos,
                        &mut first,
                        &mut snap.section_runs,
                        &mut snap.column_runs,
                        &mut pending_section_start,
                    );
                    snap.para_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(ObjectId(101)),
                    });
                    snap.list_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: None,
                    });
                    let att_id = doc.allocate_object_id()?;
                    let eq_id = doc.allocate_object_id()?;
                    let anchor = ShapeAnchor::TextAnchored {
                        attachment_id: att_id,
                        anchor_utf16: u16_pos,
                    };
                    let eq = PagesEquation::from_latex(
                        eq_id,
                        anchor,
                        &latex,
                        display_mode,
                        font_size_pt,
                        color_rgba,
                        &SecurityBudget::strict_default(),
                    )?;
                    doc.upsert_equation(&eq)?;
                    snap.attachment_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(att_id),
                    });
                    snap.text.push(OBJECT_REPLACEMENT_CHAR);
                    u16_pos += 1;
                }
                #[cfg(feature = "equation")]
                StagedBlock::InlineEquationParagraph {
                    prefix,
                    latex,
                    suffix,
                    font_size_pt,
                } => {
                    push_sep(
                        &mut snap.text,
                        &mut u16_pos,
                        &mut first,
                        &mut snap.section_runs,
                        &mut snap.column_runs,
                        &mut pending_section_start,
                    );
                    snap.para_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(ObjectId(101)),
                    });
                    snap.list_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: None,
                    });
                    snap.text.push_str(&prefix);
                    u16_pos += prefix.encode_utf16().count() as u32;

                    let att_id = doc.allocate_object_id()?;
                    let eq_id = doc.allocate_object_id()?;
                    let anchor = ShapeAnchor::TextAnchored {
                        attachment_id: att_id,
                        anchor_utf16: u16_pos,
                    };
                    let eq = PagesEquation::from_latex(
                        eq_id,
                        anchor,
                        &latex,
                        false,
                        font_size_pt,
                        0x0F17_2AFF,
                        &SecurityBudget::strict_default(),
                    )?;
                    doc.upsert_equation(&eq)?;
                    snap.attachment_runs.push(StyleRun {
                        utf16_index: u16_pos,
                        style_id: Some(att_id),
                    });
                    snap.text.push(OBJECT_REPLACEMENT_CHAR);
                    u16_pos += 1;

                    snap.text.push_str(&suffix);
                    u16_pos += suffix.encode_utf16().count() as u32;
                }
            }
        }

        if let Some((sec_id, col_id)) = pending_section_start.take() {
            snap.text.push('\n');
            u16_pos += 1;
            snap.section_runs.push(StyleRun {
                utf16_index: u16_pos,
                style_id: Some(sec_id),
            });
            snap.column_runs.push(StyleRun {
                utf16_index: u16_pos,
                style_id: Some(col_id),
            });
        }

        if snap.para_runs.is_empty() {
            snap.para_runs.push(StyleRun {
                utf16_index: 0,
                style_id: Some(ObjectId(101)),
            });
        }
        doc.write_body_snapshot(&snap)?;
        #[cfg(feature = "layout")]
        {
            Ok(Editor::from_session(
                EditorSession::new(doc),
                self.layout_cfg,
            ))
        }
        #[cfg(not(feature = "layout"))]
        {
            Ok(Editor::from_session_headless(EditorSession::new(doc)))
        }
    }
}
