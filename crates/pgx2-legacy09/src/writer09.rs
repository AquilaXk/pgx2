#![forbid(unsafe_code)]

use crate::gzip::gzip_compress_bytes;
use crate::model09::{Pages09Document, Pages09Inline, Pages09Paragraph};
use crate::xml_arena::{escape_xml_attr, escape_xml_text};
use crate::Legacy09Error;
use pgx2_container::write_stored_zip;
use pgx2_model::{
    CellValue, ColumnLayoutSpec, LineSpacingMode, ListKind, RgbaColor, TabStopAlignment,
    TextCapitalization, TextWrapMode, VerticalTextAlign,
};

pub fn write_pages09_xml(doc: &Pages09Document) -> String {
    let mut out = String::with_capacity(16_384);
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str("<sl:document xmlns:sfa=\"http://developer.apple.com/namespaces/sfa\" ");
    out.push_str("xmlns:sf=\"http://developer.apple.com/namespaces/sf\" ");
    out.push_str("xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" ");
    out.push_str("xmlns:sl=\"http://developer.apple.com/namespaces/sl\" ");
    let ver = if doc.version.is_empty() {
        "72007061400"
    } else {
        doc.version.as_str()
    };
    out.push_str(&format!("sl:version=\"{}\"", escape_xml_attr(ver)));
    if doc.page_layout_mode {
        out.push_str(" sl:page-layout=\"true\" sl:has-body=\"false\"");
        if doc.canvas_page_count > 0 {
            out.push_str(&format!(" sl:canvas-pages=\"{}\"", doc.canvas_page_count));
        }
    }
    if doc.facing_pages {
        out.push_str(" sl:facing-pages=\"true\"");
        if let Some(im) = doc.facing_inner_margin_pt {
            out.push_str(&format!(" sl:inner-margin=\"{:.2}\"", im));
        }
        if let Some(om) = doc.facing_outer_margin_pt {
            out.push_str(&format!(" sl:outer-margin=\"{:.2}\"", om));
        }
        if doc.binding_gutter_pt > 0.0 {
            out.push_str(&format!(
                " sl:binding-gutter=\"{:.2}\"",
                doc.binding_gutter_pt
            ));
        }
    }
    out.push_str(">\n");

    out.push_str("  <sl:version-history>\n");
    out.push_str("    <sl:number sfa:number=\"2009010600\" sfa:type=\"q\"/>\n");
    out.push_str("  </sl:version-history>\n");

    if !doc.metadata.creation_date.is_empty() || !doc.metadata.modified_date.is_empty() {
        out.push_str("  <sl:publication-info>\n");
        if !doc.metadata.creation_date.is_empty() {
            out.push_str(&format!(
                "    <sl:SLCreationDateProperty><sl:date sfa:ID=\"NSCalendarDate-0\" sl:val=\"{}\"/></sl:SLCreationDateProperty>\n",
                escape_xml_attr(&doc.metadata.creation_date)
            ));
        }
        if !doc.metadata.modified_date.is_empty() {
            out.push_str(&format!(
                "    <sl:SLLastModifiedDateProperty><sl:date sfa:ID=\"NSDate-0\" sl:val=\"{}\"/></sl:SLLastModifiedDateProperty>\n",
                escape_xml_attr(&doc.metadata.modified_date)
            ));
        }
        out.push_str("  </sl:publication-info>\n");
    }

    out.push_str("  <sf:metadata>\n");
    if !doc.metadata.title.is_empty() {
        out.push_str(&format!(
            "    <sf:title><sf:string sfa:string=\"{}\"/></sf:title>\n",
            escape_xml_attr(&doc.metadata.title)
        ));
    }
    if !doc.metadata.author.is_empty() {
        out.push_str(&format!(
            "    <sf:authors><sf:array-element><sf:string sfa:string=\"{}\"/></sf:array-element></sf:authors>\n",
            escape_xml_attr(&doc.metadata.author)
        ));
    }
    if !doc.metadata.keywords.is_empty() {
        out.push_str(&format!(
            "    <sf:keywords><sf:string sfa:string=\"{}\"/></sf:keywords>\n",
            escape_xml_attr(&doc.metadata.keywords)
        ));
    }
    if !doc.metadata.comment.is_empty() {
        out.push_str(&format!(
            "    <sf:comment><sf:string sfa:string=\"{}\"/></sf:comment>\n",
            escape_xml_attr(&doc.metadata.comment)
        ));
    }
    out.push_str("  </sf:metadata>\n");

    let pi = &doc.print_info;
    out.push_str(&format!(
        "  <sl:slprint-info sfa:ID=\"SLPrintInfo-0\" sl:page-width=\"{:.2}\" sl:page-height=\"{:.2}\" sl:page-scale=\"{:.2}\">\n",
        pi.page_width_pt, pi.page_height_pt, pi.page_scale
    ));
    out.push_str(&format!(
        "    <sf:page-margins sfa:ID=\"SFWPMargins-0\" sf:top=\"{:.2}\" sf:left=\"{:.2}\" sf:bottom=\"{:.2}\" sf:right=\"{:.2}\" sf:header=\"{:.2}\" sf:footer=\"{:.2}\"/>\n",
        pi.top_margin_pt,
        pi.left_margin_pt,
        pi.bottom_margin_pt,
        pi.right_margin_pt,
        pi.header_margin_pt,
        pi.footer_margin_pt
    ));
    out.push_str("  </sl:slprint-info>\n");

    out.push_str("  <sf:stylesheet sfa:ID=\"SFSStylesheet-1\">\n");
    out.push_str("    <sf:styles>\n");

    for ls in doc.list_styles.values() {
        let ltype = match ls.kind {
            ListKind::Numbered => "number",
            ListKind::Bullet => "bullet",
            ListKind::None => "none",
        };
        out.push_str(&format!(
            "      <sf:liststyle sfa:ID=\"{}\" sf:ident=\"{}\"><sf:property-map><sf:listLabelTypes><sf:array><sf:list-label-typeinfo sf:type=\"{}\"/></sf:array></sf:listLabelTypes></sf:property-map></sf:liststyle>\n",
            escape_xml_attr(&ls.id),
            escape_xml_attr(&ls.ident),
            ltype
        ));
    }

    for ps in doc.para_styles.values() {
        out.push_str(&format!(
            "      <sf:paragraphstyle sfa:ID=\"{}\" sf:ident=\"{}\" sf:name=\"{}\"",
            escape_xml_attr(&ps.id),
            escape_xml_attr(&ps.ident),
            escape_xml_attr(&ps.name)
        ));
        if let Some(p) = &ps.parent_ident {
            out.push_str(&format!(" sf:parent-ident=\"{}\"", escape_xml_attr(p)));
        }
        out.push_str(">\n        <sf:property-map>\n");
        if let Some(fnm) = &ps.font_name {
            out.push_str(&format!(
                "          <sf:fontName><sf:string sfa:string=\"{}\"/></sf:fontName>\n",
                escape_xml_attr(fnm)
            ));
        }
        if let Some(fsz) = ps.font_size_pt {
            out.push_str(&format!(
                "          <sf:fontSize><sf:number sfa:number=\"{:.2}\" sfa:type=\"f\"/></sf:fontSize>\n",
                fsz
            ));
        }
        if let Some(b) = ps.bold {
            out.push_str(&format!(
                "          <sf:bold><sf:number sfa:number=\"{}\" sfa:type=\"c\"/></sf:bold>\n",
                if b { 1 } else { 0 }
            ));
        }
        if let Some(al) = ps.alignment {
            out.push_str(&format!(
                "          <sf:alignment><sf:number sfa:number=\"{}\" sfa:type=\"i\"/></sf:alignment>\n",
                al as u32
            ));
        }
        if let Some(sb) = ps.space_before_pt {
            out.push_str(&format!(
                "          <sf:spaceBefore><sf:number sfa:number=\"{:.2}\" sfa:type=\"f\"/></sf:spaceBefore>\n",
                sb
            ));
        }
        if let Some(sa) = ps.space_after_pt {
            out.push_str(&format!(
                "          <sf:spaceAfter><sf:number sfa:number=\"{:.2}\" sfa:type=\"f\"/></sf:spaceAfter>\n",
                sa
            ));
        }
        if let Some(ol) = ps.outline_level {
            out.push_str(&format!(
                "          <sf:outlineLevel><sf:number sfa:number=\"{}\" sfa:type=\"i\"/></sf:outlineLevel>\n",
                ol
            ));
        }
        if ps.keep_with_next {
            out.push_str("          <sf:keepWithNext><sf:number sfa:number=\"1\" sfa:type=\"c\"/></sf:keepWithNext>\n");
        }
        if let Some(ri) = ps.right_indent_pt.filter(|v| v.is_finite() && *v > 0.0) {
            out.push_str(&format!(
                "          <sf:rightIndent><sf:number sfa:number=\"{:.2}\" sfa:type=\"f\"/></sf:rightIndent>\n",
                ri
            ));
        }
        if let Some(ls_mode) = ps.line_spacing_mode {
            let (mode_str, amt) = match ls_mode {
                LineSpacingMode::Multiple(m) => ("relative", m),
                LineSpacingMode::ExactPt(pt) => ("exact", pt),
                LineSpacingMode::AtLeastPt(pt) => ("at-least", pt),
                LineSpacingMode::BetweenPt(pt) => ("between", pt),
                _ => ("relative", 1.0),
            };
            out.push_str(&format!(
                "          <sf:lineSpacing><sf:linespacing sf:mode=\"{}\" sf:amt=\"{:.3}\"/></sf:lineSpacing>\n",
                mode_str, amt
            ));
        }
        if let Some(wc) = ps.widow_control {
            out.push_str(&format!(
                "          <sf:widowControl><sf:number sfa:number=\"{}\" sfa:type=\"c\"/></sf:widowControl>\n",
                if wc { 1 } else { 0 }
            ));
        }
        if !ps.tabs.is_empty() {
            out.push_str("          <sf:tabs><sf:tabs>");
            for tab in &ps.tabs {
                let align_s = match tab.alignment {
                    TabStopAlignment::Center => "center",
                    TabStopAlignment::Right => "right",
                    TabStopAlignment::Decimal => "decimal",
                    _ => "left",
                };
                out.push_str(&format!(
                    "<sf:tabstop sf:pos=\"{:.2}\" sf:align=\"{}\"",
                    tab.position_pt, align_s
                ));
                if !tab.leader.is_empty() {
                    out.push_str(&format!(" sf:leader=\"{}\"", escape_xml_attr(&tab.leader)));
                }
                out.push_str("/>");
            }
            out.push_str("</sf:tabs></sf:tabs>\n");
        }
        if let Some(fill_col) = ps.paragraph_fill {
            out.push_str("          <sf:paragraphFill>");
            append_sfa_color(&mut out, fill_col);
            out.push_str("</sf:paragraphFill>\n");
        } else if ps.is_callout {
            out.push_str("          <sf:paragraphFill>");
            append_sfa_color(&mut out, RgbaColor::CALLOUT_BG);
            out.push_str("</sf:paragraphFill>\n");
        }
        if let Some(sides) = ps.border_sides.filter(|&s| s != 0) {
            out.push_str(&format!(
                "          <sf:paragraphBorderType><sf:number sfa:number=\"{}\" sfa:type=\"i\"/></sf:paragraphBorderType>\n",
                sides
            ));
            let bw = ps.border_width_pt.unwrap_or(0.5);
            let bcol = ps.border_color.unwrap_or(RgbaColor {
                r: 0,
                g: 0,
                b: 0,
                a: 255,
            });
            out.push_str(&format!(
                "          <sf:paragraphStroke><sf:stroke sf:width=\"{:.2}\">",
                bw
            ));
            append_sfa_color(&mut out, bcol);
            out.push_str("</sf:stroke></sf:paragraphStroke>\n");
        }
        if let Some(lref) = &ps.list_style_ref {
            out.push_str(&format!(
                "          <sf:listStyle><sf:liststyle-ref sfa:IDREF=\"{}\"/></sf:listStyle>\n",
                escape_xml_attr(lref)
            ));
        }
        out.push_str("        </sf:property-map>\n      </sf:paragraphstyle>\n");
    }

    for cs in doc.char_styles.values() {
        out.push_str(&format!(
            "      <sf:characterstyle sfa:ID=\"{}\" sf:ident=\"{}\" sf:name=\"{}\">\n        <sf:property-map>\n",
            escape_xml_attr(&cs.id),
            escape_xml_attr(&cs.ident),
            escape_xml_attr(&cs.name)
        ));
        if cs.bold {
            out.push_str(
                "          <sf:bold><sf:number sfa:number=\"1\" sfa:type=\"c\"/></sf:bold>\n",
            );
        }
        if cs.italic {
            out.push_str(
                "          <sf:italic><sf:number sfa:number=\"1\" sfa:type=\"c\"/></sf:italic>\n",
            );
        }
        if cs.underline {
            out.push_str("          <sf:underline><sf:number sfa:number=\"1\" sfa:type=\"i\"/></sf:underline>\n");
        }
        if cs.strikethru {
            out.push_str("          <sf:strikethru><sf:number sfa:number=\"1\" sfa:type=\"i\"/></sf:strikethru>\n");
        }
        if cs.superscript {
            out.push_str("          <sf:superscript><sf:number sfa:number=\"1\" sfa:type=\"i\"/></sf:superscript>\n");
        } else if cs.subscript {
            out.push_str("          <sf:superscript><sf:number sfa:number=\"2\" sfa:type=\"i\"/></sf:superscript>\n");
        }
        if cs.capitalization != TextCapitalization::None {
            let cap_num = match cs.capitalization {
                TextCapitalization::AllCaps => 1,
                TextCapitalization::SmallCaps => 2,
                TextCapitalization::Title => 3,
                _ => 0,
            };
            out.push_str(&format!(
                "          <sf:capitalization><sf:number sfa:number=\"{}\" sfa:type=\"i\"/></sf:capitalization>\n",
                cap_num
            ));
        }
        if let Some(tr) = cs.tracking.filter(|v| v.is_finite()) {
            out.push_str(&format!(
                "          <sf:tracking><sf:number sfa:number=\"{:.4}\" sfa:type=\"f\"/></sf:tracking>\n",
                tr
            ));
        }
        if let Some(bs) = cs.baseline_shift_pt.filter(|v| v.is_finite()) {
            out.push_str(&format!(
                "          <sf:baselineShift><sf:number sfa:number=\"{:.2}\" sfa:type=\"f\"/></sf:baselineShift>\n",
                bs
            ));
        }
        if let Some(col) = cs.color {
            out.push_str("          <sf:fontColor>");
            append_sfa_color(&mut out, col);
            out.push_str("</sf:fontColor>\n");
        }
        if let Some(bg) = cs.background_color {
            out.push_str("          <sf:textBackground>");
            append_sfa_color(&mut out, bg);
            out.push_str("</sf:textBackground>\n");
        }
        out.push_str("        </sf:property-map>\n      </sf:characterstyle>\n");
    }

    for ls in doc.layout_styles.values() {
        out.push_str(&format!(
            "      <sf:layoutstyle sfa:ID=\"{}\" sf:ident=\"{}\">\n        <sf:property-map>\n",
            escape_xml_attr(&ls.id),
            escape_xml_attr(&ls.ident)
        ));
        match &ls.columns {
            ColumnLayoutSpec::Equal { count, gap_pt } => {
                out.push_str(&format!(
                    "          <sf:columns><sf:columns sf:equal-columns=\"true\" sf:number-of-columns=\"{}\" sf:equal-column-gap=\"{:.2}\"/></sf:columns>\n",
                    count, gap_pt
                ));
            }
            ColumnLayoutSpec::NonEqual { widths_pt, gaps_pt } => {
                out.push_str("          <sf:columns><sf:columns sf:equal-columns=\"false\">");
                for (idx, &w) in widths_pt.iter().enumerate() {
                    let g = gaps_pt.get(idx).copied().unwrap_or(0.0);
                    out.push_str(&format!(
                        "<sf:column sf:index=\"{}\" sf:width=\"{:.2}\" sf:spacing=\"{:.2}\"/>",
                        idx, w, g
                    ));
                }
                out.push_str("</sf:columns></sf:columns>\n");
            }
        }
        if ls.show_column_rule {
            out.push_str("          <sf:columnRule><sf:number sfa:number=\"1\" sfa:type=\"c\"/></sf:columnRule>\n");
        }
        let va_num = match ls.vertical_align {
            VerticalTextAlign::Top => 0,
            VerticalTextAlign::Middle => 1,
            VerticalTextAlign::Bottom => 2,
        };
        out.push_str(&format!(
            "          <sf:verticalAlignment><sf:number sfa:number=\"{}\" sfa:type=\"i\"/></sf:verticalAlignment>\n",
            va_num
        ));
        out.push_str(&format!(
            "          <sf:padding><sf:padding sf:left=\"{:.2}\" sf:top=\"{:.2}\" sf:right=\"{:.2}\" sf:bottom=\"{:.2}\"/></sf:padding>\n",
            ls.padding_pt[0], ls.padding_pt[1], ls.padding_pt[2], ls.padding_pt[3]
        ));
        out.push_str("        </sf:property-map>\n      </sf:layoutstyle>\n");
    }

    for gs in doc.graphic_styles.values() {
        out.push_str(&format!(
            "      <sf:graphic-style sfa:ID=\"{}\" sf:ident=\"{}\">\n        <sf:property-map>\n",
            escape_xml_attr(&gs.id),
            escape_xml_attr(&gs.ident)
        ));
        if let Some(fc) = gs.fill_color {
            out.push_str("          <sf:fill>");
            append_sfa_color(&mut out, fc);
            out.push_str("</sf:fill>\n");
        }
        if let Some(sc) = gs.stroke_color {
            if gs.stroke_width_pt > 0.0 {
                out.push_str(&format!(
                    "          <sf:stroke><sf:stroke sf:width=\"{:.2}\" sf:miter-limit=\"4\" sf:cap=\"butt\" sf:join=\"miter\">",
                    gs.stroke_width_pt
                ));
                append_sfa_color(&mut out, sc);
                out.push_str("</sf:stroke></sf:stroke>\n");
            }
        }
        if gs.has_shadow {
            out.push_str("          <sf:shadow><sf:shadow sf:angle=\"45\" sf:offset=\"4\" sf:radius=\"6\" sf:opacity=\"0.35\">");
            append_sfa_color(
                &mut out,
                RgbaColor {
                    r: 0,
                    g: 0,
                    b: 0,
                    a: 255,
                },
            );
            out.push_str("</sf:shadow></sf:shadow>\n");
        }
        match gs.wrap_mode {
            TextWrapMode::AroundBoundingBox { margin_pt } => {
                out.push_str(&format!(
                    "          <sf:external-text-wrap><sf:external-text-wrap sf:inline-wrap-enabled=\"true\" sf:type=\"around\" sf:margin=\"{:.2}\"/></sf:external-text-wrap>\n",
                    margin_pt
                ));
            }
            TextWrapMode::AroundContour { margin_pt } => {
                out.push_str(&format!(
                    "          <sf:external-text-wrap><sf:external-text-wrap sf:inline-wrap-enabled=\"true\" sf:type=\"around\" sf:fit-type=\"contour\" sf:margin=\"{:.2}\"/></sf:external-text-wrap>\n",
                    margin_pt
                ));
            }
            TextWrapMode::AroundAlphaChannel {
                margin_pt,
                alpha_threshold,
            } => {
                out.push_str(&format!(
                    "          <sf:external-text-wrap><sf:external-text-wrap sf:inline-wrap-enabled=\"true\" sf:type=\"around\" sf:fit-type=\"alpha\" sf:alpha-threshold=\"{:.3}\" sf:margin=\"{:.2}\"/></sf:external-text-wrap>\n",
                    (alpha_threshold as f32) / 255.0,
                    margin_pt
                ));
            }
            TextWrapMode::AboveAndBelow { margin_pt } => {
                out.push_str(&format!(
                    "          <sf:external-text-wrap><sf:external-text-wrap sf:inline-wrap-enabled=\"true\" sf:type=\"above-below\" sf:margin=\"{:.2}\"/></sf:external-text-wrap>\n",
                    margin_pt
                ));
            }
            TextWrapMode::NoneOverlay => {
                out.push_str("          <sf:external-text-wrap><sf:external-text-wrap sf:inline-wrap-enabled=\"false\" sf:type=\"none\" sf:margin=\"0\"/></sf:external-text-wrap>\n");
            }
        }
        out.push_str("        </sf:property-map>\n      </sf:graphic-style>\n");
    }

    out.push_str("    </sf:styles>\n  </sf:stylesheet>\n");

    if !doc.header_text.is_empty() {
        out.push_str(&format!(
            "  <sf:headers><sf:header sf:name=\"SFWPDefaultOddHeaderIdentifier\"><sf:text-storage sf:kind=\"header\" sfa:ID=\"SFWPStorage-Header\"><sf:stylesheet-ref sfa:IDREF=\"SFSStylesheet-1\"/><sf:text-body><sf:p sf:style=\"paragraph-style-default\">{}</sf:p></sf:text-body></sf:text-storage></sf:header></sf:headers>\n",
            escape_xml_text(&doc.header_text)
        ));
    }
    if !doc.footer_text.is_empty() {
        out.push_str(&format!(
            "  <sf:footers><sf:footer sf:name=\"SFWPDefaultOddFooterIdentifier\"><sf:text-storage sf:kind=\"header\" sfa:ID=\"SFWPStorage-Footer\"><sf:stylesheet-ref sfa:IDREF=\"SFSStylesheet-1\"/><sf:text-body><sf:p sf:style=\"paragraph-style-default\">{}</sf:p></sf:text-body></sf:text-storage></sf:footer></sf:footers>\n",
            escape_xml_text(&doc.footer_text)
        ));
    }

    let page_floating: Vec<_> = doc
        .floating_shapes
        .iter()
        .filter(|s| s.text_anchored_attachment_id.is_none())
        .collect();
    if !page_floating.is_empty() || !doc.floating_charts.is_empty() {
        out.push_str("  <sl:drawables>\n");
        let mut pages_set: std::collections::BTreeSet<u32> = std::collections::BTreeSet::new();
        for sh in &page_floating {
            pages_set.insert(sh.page_index);
        }
        for ch in &doc.floating_charts {
            pages_set.insert(ch.page_index.unwrap_or(0));
        }
        for pidx in pages_set {
            out.push_str(&format!("    <sl:page-group sl:page=\"{}\">\n", pidx));
            for sh in page_floating.iter().filter(|s| s.page_index == pidx) {
                append_drawable_shape_xml(&mut out, sh, "      ");
            }
            for ch in doc
                .floating_charts
                .iter()
                .filter(|c| c.page_index.unwrap_or(0) == pidx)
            {
                append_chart_info_xml(&mut out, ch, "      ");
            }
            out.push_str("    </sl:page-group>\n");
        }
        out.push_str("  </sl:drawables>\n");
    }

    out.push_str("  <sf:text-storage sf:kind=\"body\" sfa:ID=\"SFWPStorage-Body\">\n");
    out.push_str("    <sf:stylesheet-ref sfa:IDREF=\"SFSStylesheet-1\"/>\n");

    let anchored_shapes: Vec<_> = doc
        .floating_shapes
        .iter()
        .filter(|s| s.text_anchored_attachment_id.is_some())
        .collect();

    if !doc.tables.is_empty()
        || !doc.inline_images.is_empty()
        || !doc.charts.is_empty()
        || !doc.equations.is_empty()
        || !anchored_shapes.is_empty()
    {
        out.push_str("    <sf:attachments>\n");
        for tbl in doc.tables.values() {
            out.push_str(&format!(
                "      <sf:attachment sfa:ID=\"{}\" sfa:sfclass=\"\" sf:kind=\"tabular-attachment\">\n",
                escape_xml_attr(&tbl.attachment_id)
            ));
            out.push_str(&format!(
                "        <sf:tabular-info><sf:tabular-model sfa:ID=\"Model-{}\" sf:name=\"{}\" sf:num-header-rows=\"{}\">\n",
                escape_xml_attr(&tbl.attachment_id),
                escape_xml_attr(&tbl.name),
                tbl.header_rows
            ));
            out.push_str(&format!(
                "          <sf:grid sf:numcols=\"{}\" sf:numrows=\"{}\">\n            <sf:columns>",
                tbl.cols, tbl.rows
            ));
            for &cw in &tbl.col_widths_pt {
                out.push_str(&format!("<sf:grid-column sf:width=\"{:.2}\"/>", cw));
            }
            out.push_str("</sf:columns>\n            <sf:rows>");
            for _ in 0..tbl.rows {
                out.push_str(&format!(
                    "<sf:grid-row sf:height=\"{:.2}\"/>",
                    tbl.default_row_height_pt
                ));
            }
            out.push_str("</sf:rows>\n            <sf:datasource>\n");
            for (&(r, c), cell) in &tbl.cells {
                match &cell.value {
                    CellValue::Number(num) => {
                        out.push_str(&format!(
                            "              <sf:n sf:col=\"{}\" sf:row=\"{}\" sf:v=\"{}\"/>\n",
                            c, r, num
                        ));
                    }
                    other => {
                        let txt = other.display_text();
                        out.push_str(&format!(
                            "              <sf:t sf:col=\"{}\" sf:row=\"{}\" sf:v=\"{}\"/>\n",
                            c,
                            r,
                            escape_xml_attr(&txt)
                        ));
                    }
                }
            }
            out.push_str("            </sf:datasource>\n          </sf:grid>\n        </sf:tabular-model></sf:tabular-info>\n      </sf:attachment>\n");
        }

        for img in doc.inline_images.values() {
            out.push_str(&format!(
                "      <sf:attachment sfa:ID=\"{}\" sfa:sfclass=\"\" sf:kind=\"drawable-attachment\">\n",
                escape_xml_attr(&img.attachment_id)
            ));
            out.push_str(&format!(
                "        <sf:image sfa:ID=\"Img-{}\"><sf:geometry><sf:naturalSize sfa:w=\"{:.2}\" sfa:h=\"{:.2}\"/><sf:size sfa:w=\"{:.2}\" sfa:h=\"{:.2}\"/></sf:geometry>",
                escape_xml_attr(&img.attachment_id),
                img.width_pt,
                img.height_pt,
                img.width_pt,
                img.height_pt
            ));
            out.push_str(&format!(
                "<sf:binary sfa:ID=\"Bin-{}\"><sf:size sfa:w=\"{:.2}\" sfa:h=\"{:.2}\"/><sf:data sf:path=\"{}\" sf:displayname=\"{}\" sfa:version=\"1\"/></sf:binary></sf:image>\n      </sf:attachment>\n",
                escape_xml_attr(&img.attachment_id),
                img.width_pt,
                img.height_pt,
                escape_xml_attr(&img.file_path),
                escape_xml_attr(&img.display_name)
            ));
        }

        for sh in anchored_shapes {
            let aid = sh
                .text_anchored_attachment_id
                .as_deref()
                .unwrap_or("AttShape-0");
            out.push_str(&format!(
                "      <sf:attachment sfa:ID=\"{}\" sfa:sfclass=\"\" sf:kind=\"drawable-attachment\">\n",
                escape_xml_attr(aid)
            ));
            append_drawable_shape_xml(&mut out, sh, "        ");
            out.push_str("      </sf:attachment>\n");
        }
        for ch in doc.charts.values() {
            out.push_str(&format!(
                "      <sf:attachment sfa:ID=\"{}\" sfa:sfclass=\"\" sf:kind=\"chart-attachment\">\n",
                escape_xml_attr(&ch.attachment_id)
            ));
            append_chart_info_xml(&mut out, ch, "        ");
            out.push_str("      </sf:attachment>\n");
        }
        for eq in doc.equations.values() {
            out.push_str(&format!(
                "      <sf:attachment sfa:ID=\"{}\" sfa:sfclass=\"\" sf:kind=\"equation-attachment\">\n",
                escape_xml_attr(&eq.attachment_id)
            ));
            out.push_str(&format!(
                "        <sf:equation sfa:ID=\"Eq-{}\" sf:latex=\"{}\" sf:mathml=\"{}\" sf:display=\"{}\" sf:font-size=\"{:.2}\" sf:color=\"{}\" sf:x=\"{:.2}\" sf:y=\"{:.2}\"/>\n",
                escape_xml_attr(&eq.attachment_id),
                escape_xml_attr(&eq.latex_source),
                escape_xml_attr(&eq.mathml),
                if eq.display_mode { "true" } else { "false" },
                eq.font_size_pt,
                eq.color_rgba,
                eq.x_pt,
                eq.y_pt
            ));
            out.push_str("      </sf:attachment>\n");
        }
        out.push_str("    </sf:attachments>\n");
    }

    if !doc.footnotes.is_empty() {
        out.push_str("    <sf:footnotes>\n      <sf:text-storage sfa:ID=\"SFWPStorage-Footnotes\" sf:kind=\"footnote\">\n        <sf:stylesheet-ref sfa:IDREF=\"SFSStylesheet-1\"/>\n        <sf:text-body>\n");
        for fn_ent in &doc.footnotes {
            out.push_str(&format!(
                "          <sf:p sf:style=\"kSFWPFootnoteTextStyleIdentifier\"><sf:footnote-mark sf:mark=\"{}\"/> {}<sf:footnotebr/></sf:p>\n",
                escape_xml_attr(&fn_ent.mark),
                escape_xml_text(&fn_ent.text)
            ));
        }
        out.push_str("        </sf:text-body>\n      </sf:text-storage>\n    </sf:footnotes>\n");
    }

    out.push_str("    <sf:text-body>\n");
    for sec in &doc.sections {
        let start_str = match sec.start_kind {
            pgx2_model::SectionStartKind::ContinuousSamePage => "continuous",
            _ => "next-page",
        };
        out.push_str(&format!(
            "      <sf:section sf:name=\"{}\" sf:style=\"{}\" sf:start=\"{}\">\n",
            escape_xml_attr(&sec.name),
            escape_xml_attr(if sec.style_ref.is_empty() {
                "section-style-0"
            } else {
                &sec.style_ref
            }),
            start_str
        ));
        for (l_idx, lay) in sec.layouts.iter().enumerate() {
            let is_last_lay = l_idx + 1 == sec.layouts.len();
            out.push_str(&format!(
                "        <sf:layout sf:style=\"{}\">\n",
                escape_xml_attr(if lay.style_ref.is_empty() {
                    "layout-style-default"
                } else {
                    &lay.style_ref
                })
            ));
            for (p_idx, para) in lay.paragraphs.iter().enumerate() {
                let is_last_p = p_idx + 1 == lay.paragraphs.len();
                append_paragraph_xml(&mut out, para, !is_last_p || !is_last_lay, "          ");
            }
            out.push_str("        </sf:layout>\n");
        }
        out.push_str("      </sf:section>\n");
    }
    out.push_str("    </sf:text-body>\n  </sf:text-storage>\n</sl:document>\n");
    out
}

fn append_sfa_color(out: &mut String, c: RgbaColor) {
    out.push_str(&format!(
        "<sf:color xsi:type=\"sfa:calibrated-rgb-color-type\" sfa:r=\"{:.4}\" sfa:g=\"{:.4}\" sfa:b=\"{:.4}\" sfa:a=\"{:.4}\"/>",
        (c.r as f32) / 255.0,
        (c.g as f32) / 255.0,
        (c.b as f32) / 255.0,
        (c.a as f32) / 255.0
    ));
}

fn format_csv_f64_list(vals: &[f64]) -> String {
    vals.iter()
        .map(|v| format!("{}", v))
        .collect::<Vec<_>>()
        .join(",")
}

fn append_chart_info_xml(out: &mut String, ch: &crate::model09::Pages09Chart, indent: &str) {
    out.push_str(&format!(
        "{}<sf:chart-info sfa:ID=\"Chart-{}\" sf:title=\"{}\" sf:subtitle=\"{}\" sf:kind-code=\"{}\" sf:x=\"{:.2}\" sf:y=\"{:.2}\" sf:w=\"{:.2}\" sf:h=\"{:.2}\" sf:z=\"{}\" sf:palette=\"{}\" sf:legend=\"{}\"",
        indent,
        escape_xml_attr(&ch.attachment_id),
        escape_xml_attr(&ch.spec.title),
        escape_xml_attr(&ch.spec.subtitle),
        ch.spec.kind as u32,
        ch.x_pt,
        ch.y_pt,
        ch.spec.width_pt,
        ch.spec.height_pt,
        ch.z_order,
        ch.spec.palette as u32,
        ch.spec.legend as u32
    ));
    if let Some(ref cb) = ch.spec.category_binding {
        out.push_str(&format!(
            " sf:category-binding=\"{}\"",
            escape_xml_attr(&cb.to_qualified_a1())
        ));
    }
    if !ch.spec.primary_y_axis.value_prefix.is_empty() {
        out.push_str(&format!(
            " sf:y1-prefix=\"{}\"",
            escape_xml_attr(&ch.spec.primary_y_axis.value_prefix)
        ));
    }
    if !ch.spec.primary_y_axis.value_suffix.is_empty() {
        out.push_str(&format!(
            " sf:y1-suffix=\"{}\"",
            escape_xml_attr(&ch.spec.primary_y_axis.value_suffix)
        ));
    }
    if !ch.spec.secondary_y_axis.value_prefix.is_empty() {
        out.push_str(&format!(
            " sf:y2-prefix=\"{}\"",
            escape_xml_attr(&ch.spec.secondary_y_axis.value_prefix)
        ));
    }
    if !ch.spec.secondary_y_axis.value_suffix.is_empty() {
        out.push_str(&format!(
            " sf:y2-suffix=\"{}\"",
            escape_xml_attr(&ch.spec.secondary_y_axis.value_suffix)
        ));
    }
    out.push_str(">\n");
    if !ch.spec.categories.is_empty() {
        out.push_str(&format!("{}  <sf:categories>", indent));
        for cat in &ch.spec.categories {
            out.push_str(&format!("<sf:cat sf:v=\"{}\"/>", escape_xml_attr(cat)));
        }
        out.push_str("</sf:categories>\n");
    }
    for ser in &ch.spec.series {
        let (tk, tp) = ser.trendline.to_wire_pair();
        out.push_str(&format!(
            "{}  <sf:series sf:name=\"{}\" sf:values=\"{}\" sf:axis-role=\"{}\" sf:glyph=\"{}\" sf:curve=\"{}\" sf:labels=\"{}\" sf:trend-kind=\"{}\" sf:trend-param=\"{}\"",
            indent,
            escape_xml_attr(&ser.name),
            format_csv_f64_list(&ser.values),
            ser.axis_role as u32,
            ser.combo_glyph as u32,
            ser.curve as u32,
            if ser.show_data_labels { "true" } else { "false" },
            tk,
            tp
        ));
        if !ser.x_values.is_empty() {
            out.push_str(&format!(
                " sf:x-values=\"{}\"",
                format_csv_f64_list(&ser.x_values)
            ));
        }
        if !ser.bubble_sizes.is_empty() {
            out.push_str(&format!(
                " sf:sizes=\"{}\"",
                format_csv_f64_list(&ser.bubble_sizes)
            ));
        }
        if let Some(ref vb) = ser.value_binding {
            out.push_str(&format!(
                " sf:value-binding=\"{}\"",
                escape_xml_attr(&vb.to_qualified_a1())
            ));
        }
        out.push_str("/>\n");
    }
    out.push_str(&format!("{}</sf:chart-info>\n", indent));
}

fn append_drawable_shape_xml(
    out: &mut String,
    sh: &crate::model09::Pages09FloatingShape,
    indent: &str,
) {
    out.push_str(&format!(
        "{}<sf:drawable-shape sfa:ID=\"{}\" sfa:sfclass=\"shape\"",
        indent,
        escape_xml_attr(&sh.id)
    ));
    if let Some(tid) = sh.linked_thread_id {
        out.push_str(&format!(" sf:text-thread-id=\"{}\"", tid));
    }
    if let Some(ord) = sh.linked_order_in_thread {
        out.push_str(&format!(" sf:order-in-thread=\"{}\"", ord));
    }
    out.push_str(">\n");
    out.push_str(&format!(
        "{}  <sf:geometry sfa:ID=\"Geom-{}\" sf:angle=\"{:.2}\"><sf:naturalSize sfa:w=\"{:.2}\" sfa:h=\"{:.2}\"/><sf:size sfa:w=\"{:.2}\" sfa:h=\"{:.2}\"/><sf:position sfa:x=\"{:.2}\" sfa:y=\"{:.2}\"/></sf:geometry>\n",
        indent,
        escape_xml_attr(&sh.id),
        sh.angle_deg,
        sh.width_pt,
        sh.height_pt,
        sh.width_pt,
        sh.height_pt,
        sh.x_pt,
        sh.y_pt
    ));
    if let Some(gs) = &sh.graphic_style_ref {
        out.push_str(&format!(
            "{}  <sf:style><sf:graphic-style-ref sfa:IDREF=\"{}\"/></sf:style>\n",
            indent,
            escape_xml_attr(gs)
        ));
    }
    let path_str = sh.bezier_path.clone().unwrap_or_else(|| {
        format!(
            "M 0 0 L {:.2} 0 L {:.2} {:.2} L 0 {:.2} Z M 0 0",
            sh.width_pt, sh.width_pt, sh.height_pt, sh.height_pt
        )
    });
    out.push_str(&format!(
        "{}  <sf:path><sf:bezier-path sf:point-radius=\"{:.2}\"><sf:bezier sfa:path=\"{}\" sfa:version=\"524\"/></sf:bezier-path></sf:path>\n",
        indent,
        sh.corner_radius_pt,
        escape_xml_attr(&path_str)
    ));
    out.push_str(&format!(
        "{}  <sf:text><sf:text-storage sf:kind=\"textbox\" sfa:ID=\"BoxStorage-{}\"><sf:stylesheet-ref sfa:IDREF=\"SFSStylesheet-1\"/><sf:text-body><sf:layout sf:style=\"{}\">\n",
        indent,
        escape_xml_attr(&sh.id),
        escape_xml_attr(sh.layout_style_ref.as_deref().unwrap_or("layout-style-default"))
    ));
    let inner_indent = format!("{}    ", indent);
    for (idx, p) in sh.paragraphs.iter().enumerate() {
        append_paragraph_xml(out, p, idx + 1 < sh.paragraphs.len(), &inner_indent);
    }
    out.push_str(&format!(
        "{}  </sf:layout></sf:text-body></sf:text-storage></sf:text>\n{}</sf:drawable-shape>\n",
        indent, indent
    ));
}

fn append_paragraph_xml(
    out: &mut String,
    para: &Pages09Paragraph,
    emit_trailing_br: bool,
    indent: &str,
) {
    out.push_str(&format!(
        "{}<sf:p sf:style=\"{}\"",
        indent,
        escape_xml_attr(if para.style_ref.is_empty() {
            "paragraph-style-default"
        } else {
            &para.style_ref
        })
    ));
    if let Some(lv) = para.list_level {
        out.push_str(&format!(" sf:list-level=\"{}\"", lv));
    }
    if para.restart_list {
        out.push_str(" sf:restart-list=\"true\"");
    }
    out.push('>');

    let mut has_explicit_break = false;
    for tok in &para.inlines {
        match tok {
            Pages09Inline::Text(t) => out.push_str(&escape_xml_text(t)),
            Pages09Inline::Span { style_ref, text } => {
                out.push_str(&format!(
                    "<sf:span sf:style=\"{}\">{}</sf:span>",
                    escape_xml_attr(style_ref),
                    escape_xml_text(text)
                ));
            }
            Pages09Inline::AnnotationField { target_id, inlines } => {
                out.push_str(&format!(
                    "<sf:annotation-field sf:ranged=\"true\" sfa:ID=\"{}\">",
                    escape_xml_attr(target_id)
                ));
                for sub in inlines {
                    match sub {
                        Pages09Inline::Text(t) => out.push_str(&escape_xml_text(t)),
                        Pages09Inline::Span { style_ref, text } => {
                            out.push_str(&format!(
                                "<sf:span sf:style=\"{}\">{}</sf:span>",
                                escape_xml_attr(style_ref),
                                escape_xml_text(text)
                            ));
                        }
                        Pages09Inline::Tab => out.push_str("<sf:tab/>"),
                        Pages09Inline::SoftLineBreak => out.push_str("<sf:lnbr/>"),
                        _ => {}
                    }
                }
                out.push_str("</sf:annotation-field>");
            }
            Pages09Inline::Tab => out.push_str("<sf:tab/>"),
            Pages09Inline::SoftLineBreak => out.push_str("<sf:lnbr/>"),
            Pages09Inline::PageBreak => {
                out.push_str("<sf:pgbr/>");
                has_explicit_break = true;
            }
            Pages09Inline::SectionBreak => {
                out.push_str("<sf:sectbr/>");
                has_explicit_break = true;
            }
            Pages09Inline::LayoutBreak => {
                out.push_str("<sf:layoutbr/>");
                has_explicit_break = true;
            }
            Pages09Inline::Hyperlink {
                href,
                style_ref,
                text,
            } => {
                out.push_str(&format!("<sf:link href=\"{}\">", escape_xml_attr(href)));
                if let Some(sr) = style_ref {
                    out.push_str(&format!(
                        "<sf:span sf:style=\"{}\">{}</sf:span>",
                        escape_xml_attr(sr),
                        escape_xml_text(text)
                    ));
                } else {
                    out.push_str(&escape_xml_text(text));
                }
                out.push_str("</sf:link>");
            }
            Pages09Inline::FootnoteRef { index, autonumber } => {
                out.push_str(&format!(
                    "<sf:footnote sf:index=\"{}\" sf:autonumber=\"{}\"/>",
                    index,
                    if *autonumber { "YES" } else { "NO" }
                ));
            }
            Pages09Inline::DateTimeField {
                format,
                display_text,
            } => {
                out.push_str(&format!(
                    "<sf:date-time sf:format=\"{}\">{}</sf:date-time>",
                    escape_xml_attr(format),
                    escape_xml_text(display_text)
                ));
            }
            Pages09Inline::PageNumberField { cached_value } => {
                out.push_str(&format!("<sf:page-number sf:value=\"{}\"/>", cached_value));
            }
            Pages09Inline::PageCountField { cached_value } => {
                out.push_str(&format!("<sf:page-count sf:value=\"{}\"/>", cached_value));
            }
            Pages09Inline::Bookmark { name, text } => {
                out.push_str(&format!(
                    "<sf:bookmark sf:name=\"{}\">{}</sf:bookmark>",
                    escape_xml_attr(name),
                    escape_xml_text(text)
                ));
            }
            Pages09Inline::AttachmentRef { attachment_id } => {
                out.push_str(&format!(
                    "<sf:attachment-ref sfa:IDREF=\"{}\" sf:kind=\"drawable-attachment\"/>",
                    escape_xml_attr(attachment_id)
                ));
            }
        }
    }
    if emit_trailing_br && !has_explicit_break {
        out.push_str("<sf:br/>");
    }
    out.push_str("</sf:p>\n");
}

pub fn write_pages09_zip_bytes(
    doc: &Pages09Document,
    compress_xml_gz: bool,
) -> Result<Vec<u8>, Legacy09Error> {
    let xml = write_pages09_xml(doc);
    let mut entries = Vec::with_capacity(doc.media_assets.len() + 2);
    if compress_xml_gz {
        entries.push((
            "index.xml.gz".to_string(),
            gzip_compress_bytes(xml.as_bytes()),
        ));
    } else {
        entries.push(("index.xml".to_string(), xml.into_bytes()));
    }
    entries.push(("Contents/PkgInfo".to_string(), b"BNDLpgs2".to_vec()));
    for (name, bytes) in &doc.media_assets {
        entries.push((name.clone(), bytes.clone()));
    }
    write_stored_zip(&entries).map_err(Legacy09Error::Container)
}
