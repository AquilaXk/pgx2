#![forbid(unsafe_code)]

//! Comprehensive unit and adversarial Fail-Closed tests for legacy `'09` XML fidelity (P2-1):
//! CMYK color conversion, paragraph style completeness and `<sf:null/>` resets,
//! character style subscript/typography, `<sl:section-prototypes>`, `<sf:sectionstyle>`,
//! `<sf:group>` nested drawables, `<sf:line>` drawables, and `<sl:master-groups>`.

use pgx2_contracts::SecurityBudget;
use pgx2_legacy09::{
    migrate_pages09_to_iwa, open_pages09_zip_bytes, parse_pages09_xml, Legacy09Error,
};
use pgx2_model::{
    LineSpacingMode, PageNumberFormat, PageNumberStartMode, RgbaColor, SectionStartKind,
    TabStopAlignment, TextCapitalization,
};
use std::path::PathBuf;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf()
}

fn wrap_pages09_doc(inner: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <sl:document xmlns:sfa=\"http://developer.apple.com/namespaces/sfa\" \
         xmlns:sf=\"http://developer.apple.com/namespaces/sf\" \
         xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" \
         xmlns:sl=\"http://developer.apple.com/namespaces/sl\" sl:version=\"72007061400\">\n\
         {inner}\n\
         </sl:document>\n"
    )
}

#[test]
fn cmyk_color_decoding_with_optional_alpha_and_non_finite_rejection() {
    let xml = wrap_pages09_doc(
        "<sf:stylesheet sfa:ID=\"SS-1\"><sf:styles>\
           <sf:paragraphstyle sfa:ID=\"PS-CYAN\" sf:ident=\"ps-cyan\"><sf:property-map>\
             <sf:fontColor><sf:color xsi:type=\"sfa:device-cmyk-color-type\" sfa:c=\"1\" sfa:m=\"0\" sfa:y=\"0\" sfa:k=\"0\"/></sf:fontColor>\
             <sf:paragraphFill><sf:color xsi:type=\"sfa:device-cmyk-color-type\" sfa:c=\"0\" sfa:m=\"1\" sfa:y=\"1\" sfa:k=\"0\" sfa:a=\"0.5\"/></sf:paragraphFill>\
           </sf:property-map></sf:paragraphstyle>\
           <sf:paragraphstyle sfa:ID=\"PS-GRAY\" sf:ident=\"ps-gray\"><sf:property-map>\
             <sf:fontColor><sf:color xsi:type=\"sfa:device-cmyk-color-type\" sfa:c=\"0\" sfa:m=\"0\" sfa:y=\"0\" sfa:k=\"0.3\"/></sf:fontColor>\
             <sf:paragraphFill><sf:color xsi:type=\"sfa:device-cmyk-color-type\" sfa:c=\"0\" sfa:m=\"0\" sfa:y=\"0\" sfa:k=\"1\"/></sf:paragraphFill>\
           </sf:property-map></sf:paragraphstyle>\
           <sf:paragraphstyle sfa:ID=\"PS-NAN\" sf:ident=\"ps-nan\"><sf:property-map>\
             <sf:fontColor><sf:color xsi:type=\"sfa:device-cmyk-color-type\" sfa:c=\"NaN\" sfa:m=\"0\" sfa:y=\"0\" sfa:k=\"0\"/></sf:fontColor>\
             <sf:paragraphFill><sf:color xsi:type=\"sfa:device-cmyk-color-type\" sfa:c=\"1.5\" sfa:m=\"-0.2\" sfa:y=\"0\" sfa:k=\"0\"/></sf:paragraphFill>\
           </sf:property-map></sf:paragraphstyle>\
         </sf:styles></sf:stylesheet>\
         <sf:text-storage><sf:text-body><sf:section><sf:layout>\
           <sf:p sf:style=\"PS-CYAN\">Cyan text</sf:p>\
           <sf:p sf:style=\"PS-GRAY\">Gray text</sf:p>\
         </sf:layout></sf:section></sf:text-body></sf:text-storage>",
    );
    let doc09 = parse_pages09_xml(&xml, &SecurityBudget::strict_default()).expect("parse CMYK");

    let cyan = doc09.para_styles.get("PS-CYAN").expect("PS-CYAN");
    assert_eq!(
        cyan.font_color,
        Some(RgbaColor {
            r: 0,
            g: 255,
            b: 255,
            a: 255,
        })
    );
    assert_eq!(
        cyan.paragraph_fill,
        Some(RgbaColor {
            r: 255,
            g: 0,
            b: 0,
            a: 128,
        })
    );

    let gray = doc09.para_styles.get("PS-GRAY").expect("PS-GRAY");
    assert_eq!(
        gray.font_color,
        Some(RgbaColor {
            r: 179,
            g: 179,
            b: 179,
            a: 255,
        })
    );
    assert_eq!(
        gray.paragraph_fill,
        Some(RgbaColor {
            r: 0,
            g: 0,
            b: 0,
            a: 255,
        })
    );

    let nan_st = doc09.para_styles.get("PS-NAN").expect("PS-NAN");
    assert_eq!(nan_st.font_color, None);
    assert_eq!(
        nan_st.paragraph_fill,
        Some(RgbaColor {
            r: 0,
            g: 255,
            b: 255,
            a: 255,
        })
    );

    let mut iwa = migrate_pages09_to_iwa(&doc09).expect("migrate CMYK");
    let ext_styles = iwa.extended_paragraph_styles().expect("extended para");
    assert!(ext_styles.values().any(|e| {
        e.paragraph_fill_rgba
            == Some(RgbaColor {
                r: 255,
                g: 0,
                b: 0,
                a: 128,
            })
    }));
}

#[test]
fn para_style_all_four_line_spacing_modes_and_iwa_migration() {
    let xml = wrap_pages09_doc(
        "<sf:stylesheet sfa:ID=\"SS-LS\"><sf:styles>\
           <sf:paragraphstyle sfa:ID=\"PS-REL\" sf:ident=\"ps-rel\"><sf:property-map>\
             <sf:lineSpacing><sf:linespacing sfa:ID=\"LS-REL\" sf:mode=\"relative\" sf:amt=\"1.5\"/></sf:lineSpacing>\
           </sf:property-map></sf:paragraphstyle>\
           <sf:paragraphstyle sfa:ID=\"PS-EXACT\" sf:ident=\"ps-exact\"><sf:property-map>\
             <sf:lineSpacing><sf:linespacing sfa:ID=\"LS-EXACT\" sf:mode=\"exact\" sf:amt=\"18\"/></sf:lineSpacing>\
           </sf:property-map></sf:paragraphstyle>\
           <sf:paragraphstyle sfa:ID=\"PS-ATLEAST\" sf:ident=\"ps-atleast\"><sf:property-map>\
             <sf:lineSpacing><sf:linespacing sf:mode=\"at-least\" sf:amt=\"14.5\"/></sf:lineSpacing>\
           </sf:property-map></sf:paragraphstyle>\
           <sf:paragraphstyle sfa:ID=\"PS-BETWEEN\" sf:ident=\"ps-between\"><sf:property-map>\
             <sf:lineSpacing><sf:linespacing sf:mode=\"between\" sf:amt=\"6\"/></sf:lineSpacing>\
           </sf:property-map></sf:paragraphstyle>\
           <sf:paragraphstyle sfa:ID=\"PS-REF\" sf:ident=\"ps-ref\"><sf:property-map>\
             <sf:lineSpacing><sf:linespacing-ref sfa:IDREF=\"LS-EXACT\"/></sf:lineSpacing>\
           </sf:property-map></sf:paragraphstyle>\
           <sf:paragraphstyle sfa:ID=\"PS-BAD\" sf:ident=\"ps-bad\"><sf:property-map>\
             <sf:lineSpacing><sf:linespacing sf:mode=\"exact\" sf:amt=\"NaN\"/></sf:lineSpacing>\
           </sf:property-map></sf:paragraphstyle>\
         </sf:styles></sf:stylesheet>\
         <sf:text-storage><sf:text-body><sf:section><sf:layout>\
           <sf:p sf:style=\"PS-REL\">Rel</sf:p>\
           <sf:p sf:style=\"PS-EXACT\">Exact</sf:p>\
           <sf:p sf:style=\"PS-ATLEAST\">AtLeast</sf:p>\
           <sf:p sf:style=\"PS-BETWEEN\">Between</sf:p>\
         </sf:layout></sf:section></sf:text-body></sf:text-storage>",
    );
    let doc09 = parse_pages09_xml(&xml, &SecurityBudget::strict_default()).expect("parse ls");
    assert_eq!(
        doc09.para_styles["PS-REL"].line_spacing_mode,
        Some(LineSpacingMode::Multiple(1.5))
    );
    assert_eq!(doc09.para_styles["PS-REL"].line_spacing, Some(1.5));
    assert_eq!(
        doc09.para_styles["PS-EXACT"].line_spacing_mode,
        Some(LineSpacingMode::ExactPt(18.0))
    );
    assert_eq!(
        doc09.para_styles["PS-ATLEAST"].line_spacing_mode,
        Some(LineSpacingMode::AtLeastPt(14.5))
    );
    assert_eq!(
        doc09.para_styles["PS-BETWEEN"].line_spacing_mode,
        Some(LineSpacingMode::BetweenPt(6.0))
    );
    assert_eq!(
        doc09.para_styles["PS-REF"].line_spacing_mode,
        Some(LineSpacingMode::ExactPt(18.0))
    );
    assert_eq!(doc09.para_styles["PS-BAD"].line_spacing_mode, None);

    let mut iwa = migrate_pages09_to_iwa(&doc09).expect("migrate ls");
    let ext = iwa.extended_paragraph_styles().expect("extended para");
    assert!(ext
        .values()
        .any(|e| e.line_spacing == Some(LineSpacingMode::Multiple(1.5))));
    assert!(ext
        .values()
        .any(|e| e.line_spacing == Some(LineSpacingMode::ExactPt(18.0))));
    assert!(ext
        .values()
        .any(|e| e.line_spacing == Some(LineSpacingMode::AtLeastPt(14.5))));
    assert!(ext
        .values()
        .any(|e| e.line_spacing == Some(LineSpacingMode::BetweenPt(6.0))));
}

#[test]
fn para_style_fill_right_indent_tabs_borders_widow_control_and_null_resets() {
    let xml = wrap_pages09_doc(
        "<sf:stylesheet sfa:ID=\"SS-P\"><sf:styles>\
           <sf:liststyle sfa:ID=\"LS-BUL\" sf:ident=\"ls-bul\"><sf:property-map>\
             <sf:listLabelTypes><sf:array><sf:list-label-typeinfo sf:type=\"bullet\"/></sf:array></sf:listLabelTypes>\
           </sf:property-map></sf:liststyle>\
           <sf:paragraphstyle sfa:ID=\"PS-PARENT\" sf:ident=\"ps-parent\" sf:name=\"ParentBox\">\
             <sf:property-map>\
               <sf:fontName><sf:string sfa:string=\"Georgia\"/></sf:fontName>\
               <sf:fontSize><sf:number sfa:number=\"13\" sfa:type=\"f\"/></sf:fontSize>\
               <sf:rightIndent><sf:number sfa:number=\"28.5\" sfa:type=\"f\"/></sf:rightIndent>\
               <sf:widowControl><sf:number sfa:number=\"0\" sfa:type=\"c\"/></sf:widowControl>\
               <sf:paragraphFill><sf:color sfa:r=\"0.2\" sfa:g=\"0.4\" sfa:b=\"0.8\" sfa:a=\"1\"/></sf:paragraphFill>\
               <sf:tabs><sf:tabs sfa:ID=\"TABS-1\">\
                 <sf:tabstop sf:pos=\"72\" sf:align=\"left\"/>\
                 <sf:tabstop sf:pos=\"216\" sf:align=\"center\" sf:leader=\".\"/>\
                 <sf:tabstop sf:pos=\"360\" sf:align=\"decimal\"/>\
                 <sf:tabstop sf:pos=\"432\" sf:align=\"right\"/>\
               </sf:tabs></sf:tabs>\
               <sf:paragraphBorders sf:sides=\"top,bottom\" sf:width=\"1.5\" sf:offset=\"6\">\
                 <sf:color sfa:r=\"0.1\" sfa:g=\"0.2\" sfa:b=\"0.3\" sfa:a=\"1\"/>\
               </sf:paragraphBorders>\
               <sf:listStyle><sf:liststyle-ref sfa:IDREF=\"LS-BUL\"/></sf:listStyle>\
             </sf:property-map>\
           </sf:paragraphstyle>\
           <sf:paragraphstyle sfa:ID=\"PS-CHILD-CLEAR\" sf:ident=\"ps-child-clear\" sf:parent-ident=\"ps-parent\" sf:name=\"ChildPlain\">\
             <sf:property-map>\
               <sf:fontName/>\
               <sf:fontSize/>\
               <sf:paragraphFill><sf:null/></sf:paragraphFill>\
               <sf:paragraphBorders><sf:null/></sf:paragraphBorders>\
               <sf:tabs><sf:null/></sf:tabs>\
               <sf:listStyle><sf:null/></sf:listStyle>\
               <sf:widowControl><sf:number sfa:number=\"1\" sfa:type=\"c\"/></sf:widowControl>\
             </sf:property-map>\
           </sf:paragraphstyle>\
         </sf:styles></sf:stylesheet>\
         <sf:text-storage><sf:text-body><sf:section><sf:layout>\
           <sf:p sf:style=\"PS-PARENT\">Parent paragraph</sf:p>\
           <sf:p sf:style=\"PS-CHILD-CLEAR\">Child cleared paragraph</sf:p>\
         </sf:layout></sf:section></sf:text-body></sf:text-storage>",
    );
    let doc09 = parse_pages09_xml(&xml, &SecurityBudget::strict_default()).expect("parse para");
    let parent = doc09.para_styles.get("PS-PARENT").expect("PS-PARENT");
    assert_eq!(parent.right_indent_pt, Some(28.5));
    assert_eq!(parent.widow_control, Some(false));
    assert_eq!(
        parent.paragraph_fill,
        Some(RgbaColor {
            r: 51,
            g: 102,
            b: 204,
            a: 255,
        })
    );
    assert!(parent.is_callout);
    assert_eq!(parent.tabs.len(), 4);
    assert_eq!(parent.tabs[0].alignment, TabStopAlignment::Left);
    assert_eq!(parent.tabs[1].alignment, TabStopAlignment::Center);
    assert_eq!(parent.tabs[1].leader, ".");
    assert_eq!(parent.tabs[2].alignment, TabStopAlignment::Decimal);
    assert_eq!(parent.tabs[3].alignment, TabStopAlignment::Right);
    assert_eq!(parent.border_sides, Some(3));
    assert_eq!(parent.border_width_pt, Some(1.5));
    assert_eq!(parent.border_offset_pt, Some(6.0));
    assert_eq!(
        parent.border_color,
        Some(RgbaColor {
            r: 26,
            g: 51,
            b: 77,
            a: 255,
        })
    );
    assert_eq!(parent.list_style_ref.as_deref(), Some("LS-BUL"));

    let child = doc09
        .para_styles
        .get("PS-CHILD-CLEAR")
        .expect("PS-CHILD-CLEAR");
    assert_eq!(child.font_name.as_deref(), Some("Georgia"));
    assert_eq!(child.font_size_pt, Some(13.0));
    assert_eq!(child.right_indent_pt, Some(28.5));
    assert_eq!(child.paragraph_fill, None);
    assert!(!child.is_callout);
    assert!(child.clear_paragraph_fill);
    assert_eq!(child.border_sides, None);
    assert!(child.clear_paragraph_borders);
    assert!(child.tabs.is_empty());
    assert!(child.clear_tabs);
    assert_eq!(child.list_style_ref, None);
    assert!(child.clear_list_style);
    assert_eq!(child.widow_control, Some(true));

    let mut iwa = migrate_pages09_to_iwa(&doc09).expect("migrate para");
    let styles = iwa.paragraph_styles().expect("para styles");
    let ext = iwa.extended_paragraph_styles().expect("ext para styles");

    let iwa_parent = styles
        .iter()
        .find(|s| s.identifier == "ps-parent")
        .expect("iwa ps-parent");
    assert_eq!(iwa_parent.border_sides, 3);
    assert!((iwa_parent.border_width_pt - 1.5).abs() < 0.01);
    assert!((iwa_parent.border_offset_pt - 6.0).abs() < 0.01);
    assert!(iwa_parent.is_callout);

    let ext_parent = ext.get(&iwa_parent.id).expect("ext ps-parent");
    assert!((ext_parent.right_indent_pt - 28.5).abs() < 0.01);
    assert_eq!(ext_parent.widow_control, Some(false));
    assert_eq!(ext_parent.tabs.len(), 4);
    assert_eq!(ext_parent.tabs[1].leader, ".");
    assert_eq!(ext_parent.paragraph_fill_rgba, parent.paragraph_fill);

    let iwa_child = styles
        .iter()
        .find(|s| s.identifier == "ps-child-clear")
        .expect("iwa ps-child-clear");
    assert_eq!(iwa_child.border_sides, 0);
    assert_eq!(iwa_child.background_color, None);
    assert!(!iwa_child.is_callout);
    assert!((iwa_child.font_size_pt - 13.0).abs() < 0.01);
    let ext_child = ext.get(&iwa_child.id).expect("ext ps-child-clear");
    assert_eq!(ext_child.paragraph_fill_rgba, None);
    assert!(ext_child.tabs.is_empty());
    assert_eq!(ext_child.widow_control, Some(true));
}

#[test]
fn char_style_subscript_null_reset_capitalization_tracking_baseline_and_background() {
    let xml = wrap_pages09_doc(
        "<sf:stylesheet sfa:ID=\"SS-C\"><sf:styles>\
           <sf:characterstyle sfa:ID=\"CS-BASE\" sf:ident=\"cs-base\"><sf:property-map>\
             <sf:bold><sf:number sfa:number=\"1\" sfa:type=\"c\"/></sf:bold>\
             <sf:superscript><sf:number sfa:number=\"1\" sfa:type=\"i\"/></sf:superscript>\
             <sf:capitalization><sf:number sfa:number=\"1\" sfa:type=\"i\"/></sf:capitalization>\
             <sf:tracking><sf:number sfa:number=\"0.05\" sfa:type=\"f\"/></sf:tracking>\
             <sf:baselineShift><sf:number sfa:number=\"3.0\" sfa:type=\"f\"/></sf:baselineShift>\
             <sf:fontColor><sf:color sfa:r=\"0\" sfa:g=\"0\" sfa:b=\"0.5\" sfa:a=\"1\"/></sf:fontColor>\
             <sf:textBackground><sf:color sfa:r=\"1\" sfa:g=\"1\" sfa:b=\"0\" sfa:a=\"1\"/></sf:textBackground>\
           </sf:property-map></sf:characterstyle>\
           <sf:characterstyle sfa:ID=\"CS-SUB-NEG\" sf:ident=\"cs-sub-neg\" sf:parent-ident=\"cs-base\"><sf:property-map>\
             <sf:superscript><sf:number sfa:number=\"-1\" sfa:type=\"i\"/></sf:superscript>\
             <sf:capitalization><sf:number sfa:number=\"2\" sfa:type=\"i\"/></sf:capitalization>\
             <sf:tracking><sf:number sfa:number=\"-0.02\" sfa:type=\"f\"/></sf:tracking>\
             <sf:baselineShift><sf:number sfa:number=\"-1.5\" sfa:type=\"f\"/></sf:baselineShift>\
           </sf:property-map></sf:characterstyle>\
           <sf:characterstyle sfa:ID=\"CS-SUB-TWO\" sf:ident=\"cs-sub-two\" sf:parent-ident=\"cs-base\"><sf:property-map>\
             <sf:superscript><sf:number sfa:number=\"2\" sfa:type=\"i\"/></sf:superscript>\
             <sf:capitalization><sf:number sfa:number=\"3\" sfa:type=\"i\"/></sf:capitalization>\
           </sf:property-map></sf:characterstyle>\
           <sf:characterstyle sfa:ID=\"CS-RESET\" sf:ident=\"cs-reset\" sf:parent-ident=\"cs-base\"><sf:property-map>\
             <sf:bold><sf:null/></sf:bold>\
             <sf:superscript><sf:null/></sf:superscript>\
             <sf:capitalization><sf:null/></sf:capitalization>\
             <sf:tracking><sf:null/></sf:tracking>\
             <sf:baselineShift><sf:null/></sf:baselineShift>\
             <sf:fontColor><sf:null/></sf:fontColor>\
             <sf:textBackground><sf:null/></sf:textBackground>\
           </sf:property-map></sf:characterstyle>\
         </sf:styles></sf:stylesheet>\
         <sf:text-storage><sf:text-body><sf:section><sf:layout>\
           <sf:p><sf:span sf:style=\"CS-SUB-NEG\">H2O</sf:span> <sf:span sf:style=\"CS-SUB-TWO\">CO2</sf:span> <sf:span sf:style=\"CS-RESET\">plain</sf:span></sf:p>\
         </sf:layout></sf:section></sf:text-body></sf:text-storage>",
    );
    let doc09 = parse_pages09_xml(&xml, &SecurityBudget::strict_default()).expect("parse char");

    let base = &doc09.char_styles["CS-BASE"];
    assert!(base.bold && base.superscript && !base.subscript);
    assert_eq!(base.capitalization, TextCapitalization::AllCaps);
    assert_eq!(base.tracking, Some(0.05));
    assert_eq!(base.baseline_shift_pt, Some(3.0));
    assert_eq!(
        base.background_color,
        Some(RgbaColor {
            r: 255,
            g: 255,
            b: 0,
            a: 255,
        })
    );

    let sub_neg = &doc09.char_styles["CS-SUB-NEG"];
    assert!(sub_neg.bold && !sub_neg.superscript && sub_neg.subscript);
    assert_eq!(sub_neg.capitalization, TextCapitalization::SmallCaps);
    assert_eq!(sub_neg.tracking, Some(-0.02));
    assert_eq!(sub_neg.baseline_shift_pt, Some(-1.5));
    assert_eq!(sub_neg.background_color, base.background_color);

    let sub_two = &doc09.char_styles["CS-SUB-TWO"];
    assert!(!sub_two.superscript && sub_two.subscript);
    assert_eq!(sub_two.capitalization, TextCapitalization::Title);

    let reset = &doc09.char_styles["CS-RESET"];
    assert!(!reset.bold && !reset.superscript && !reset.subscript);
    assert_eq!(reset.capitalization, TextCapitalization::None);
    assert_eq!(reset.tracking, None);
    assert_eq!(reset.baseline_shift_pt, None);
    assert_eq!(reset.color, None);
    assert_eq!(reset.background_color, None);

    let mut iwa = migrate_pages09_to_iwa(&doc09).expect("migrate char");
    let cstyles = iwa.character_styles().expect("char styles");
    let ext_cstyles = iwa.extended_character_styles().expect("ext char styles");
    assert!(cstyles.values().any(|c| c.subscript && !c.superscript));
    assert!(cstyles.values().any(|c| {
        c.background_color
            == Some(RgbaColor {
                r: 255,
                g: 255,
                b: 0,
                a: 255,
            })
    }));
    assert!(ext_cstyles.values().any(|e| {
        e.capitalization == TextCapitalization::SmallCaps
            && e.tracking.is_some_and(|t| (t + 0.02).abs() < 1e-4)
            && e.baseline_shift_pt.is_some_and(|b| (b + 1.5).abs() < 1e-4)
    }));
}

#[test]
fn section_prototypes_stylesheet_and_per_section_sectionstyle_hf_and_numbering() {
    let xml = wrap_pages09_doc(
        "<sl:section-prototypes>\
           <sl:prototype sl:name=\"Chapter\">\
             <sf:stylesheet sfa:ID=\"SS-PROTO\"><sf:styles>\
               <sf:paragraphstyle sfa:ID=\"PS-BODY\" sf:ident=\"paragraph-style-default\" sf:name=\"ProtoBody\">\
                 <sf:property-map><sf:fontSize><sf:number sfa:number=\"9\" sfa:type=\"f\"/></sf:fontSize></sf:property-map>\
               </sf:paragraphstyle>\
               <sf:paragraphstyle sfa:ID=\"PS-PROTO-ONLY\" sf:ident=\"ps-proto-only\" sf:name=\"ProtoOnly\">\
                 <sf:property-map><sf:fontSize><sf:number sfa:number=\"16\" sfa:type=\"f\"/></sf:fontSize></sf:property-map>\
               </sf:paragraphstyle>\
               <sf:sectionstyle sfa:ID=\"SS-SEC2\" sf:ident=\"section-style-ch2\" sf:name=\"Chapter 2 Master\">\
                 <sf:property-map>\
                   <sf:startKind><sf:number sfa:number=\"1\" sfa:type=\"i\"/></sf:startKind>\
                   <sf:inheritPreviousHF><sf:number sfa:number=\"0\" sfa:type=\"c\"/></sf:inheritPreviousHF>\
                   <sf:sectionPageNumberKind><sf:number sfa:number=\"1\" sfa:type=\"i\"/></sf:sectionPageNumberKind>\
                   <sf:sectionPageNumberStart><sf:number sfa:number=\"10\" sfa:type=\"i\"/></sf:sectionPageNumberStart>\
                   <sf:sectionPageNumberFormat><sf:string sfa:string=\"arabic\"/></sf:sectionPageNumberFormat>\
                   <sf:oddPageMaster><sf:pagemaster sl:header=\"H-CH2\" sl:footer=\"F-CH2\"/></sf:oddPageMaster>\
                 </sf:property-map>\
               </sf:sectionstyle>\
             </sf:styles></sf:stylesheet>\
           </sl:prototype>\
         </sl:section-prototypes>\
         <sf:stylesheet sfa:ID=\"SS-MAIN\"><sf:styles>\
           <sf:paragraphstyle sfa:ID=\"PS-BODY\" sf:ident=\"paragraph-style-default\" sf:name=\"MainBody\">\
             <sf:property-map><sf:fontSize><sf:number sfa:number=\"12\" sfa:type=\"f\"/></sf:fontSize></sf:property-map>\
           </sf:paragraphstyle>\
           <sf:sectionstyle sfa:ID=\"SS-SEC1\" sf:ident=\"section-style-front\" sf:name=\"Front Matter\">\
             <sf:property-map>\
               <sf:inheritPreviousHF><sf:number sfa:number=\"0\" sfa:type=\"c\"/></sf:inheritPreviousHF>\
               <sf:pageMasterFirstPageDifferent><sf:number sfa:number=\"1\" sfa:type=\"c\"/></sf:pageMasterFirstPageDifferent>\
               <sf:pageMasterLeftRightPagesDifferent><sf:number sfa:number=\"1\" sfa:type=\"c\"/></sf:pageMasterLeftRightPagesDifferent>\
               <sf:sectionPageNumberKind><sf:number sfa:number=\"1\" sfa:type=\"i\"/></sf:sectionPageNumberKind>\
               <sf:sectionPageNumberStart><sf:number sfa:number=\"1\" sfa:type=\"i\"/></sf:sectionPageNumberStart>\
               <sf:firstPageMaster><sf:pagemaster sl:header=\"H-S1-FIRST\" sl:footer=\"\"/></sf:firstPageMaster>\
               <sf:oddPageMaster><sf:pagemaster sl:header=\"H-S1-ODD\" sl:footer=\"F-S1-ODD\"/></sf:oddPageMaster>\
               <sf:evenPageMaster><sf:pagemaster sl:header=\"H-S1-EVEN\" sl:footer=\"F-S1-ODD\"/></sf:evenPageMaster>\
             </sf:property-map>\
           </sf:sectionstyle>\
         </sf:styles></sf:stylesheet>\
         <sf:headers>\
           <sf:header sf:name=\"H-S1-FIRST\"><sf:text-storage><sf:text-body><sf:p>Cover Header</sf:p></sf:text-body></sf:text-storage></sf:header>\
           <sf:header sf:name=\"H-S1-ODD\"><sf:text-storage><sf:text-body><sf:p>Preface Odd</sf:p></sf:text-body></sf:text-storage></sf:header>\
           <sf:header sf:name=\"H-S1-EVEN\"><sf:text-storage><sf:text-body><sf:p>Preface Even</sf:p></sf:text-body></sf:text-storage></sf:header>\
           <sf:header sf:name=\"H-CH2\"><sf:text-storage><sf:text-body><sf:p>Chapter Two</sf:p></sf:text-body></sf:text-storage></sf:header>\
         </sf:headers>\
         <sf:footers>\
           <sf:footer sf:name=\"F-S1-ODD\"><sf:text-storage><sf:text-body><sf:p><sf:page-number sf:format=\"lower-roman\" sf:value=\"i\"/></sf:p></sf:text-body></sf:text-storage></sf:footer>\
           <sf:footer sf:name=\"F-CH2\"><sf:text-storage><sf:text-body><sf:p>Page <sf:page-number sf:format=\"arabic\" sf:value=\"10\"/></sf:p></sf:text-body></sf:text-storage></sf:footer>\
         </sf:footers>\
         <sf:text-storage><sf:text-body>\
           <sf:section sf:name=\"Front\" sf:style=\"section-style-front\">\
             <sf:layout><sf:p sf:style=\"PS-BODY\">Front text</sf:p></sf:layout>\
           </sf:section>\
           <sf:section sf:name=\"Ch2\" sf:style=\"section-style-ch2\">\
             <sf:layout><sf:p sf:style=\"PS-PROTO-ONLY\">Chapter 2 text</sf:p></sf:layout>\
           </sf:section>\
         </sf:text-body></sf:text-storage>",
    );
    let doc09 = parse_pages09_xml(&xml, &SecurityBudget::strict_default()).expect("parse sections");
    assert_eq!(doc09.para_styles["PS-BODY"].font_size_pt, Some(12.0));
    assert_eq!(doc09.para_styles["PS-PROTO-ONLY"].font_size_pt, Some(16.0));
    assert!(doc09.resolve_section_style("section-style-front").is_some());
    let ch2_ss = doc09
        .resolve_section_style("section-style-ch2")
        .expect("prototype section style");
    assert_eq!(ch2_ss.start_kind, Some(SectionStartKind::OddPage));
    assert!(!ch2_ss.inherit_previous_hf);
    assert!(ch2_ss.page_number_restart);
    assert_eq!(ch2_ss.page_number_start, 10);
    assert_eq!(ch2_ss.odd_header_name.as_deref(), Some("H-CH2"));

    let mut iwa = migrate_pages09_to_iwa(&doc09).expect("migrate sections");
    let sections = iwa.sections().expect("iwa sections");
    assert_eq!(sections.len(), 2);
    assert_eq!(sections[1].start_kind, SectionStartKind::OddPage);

    let masters = iwa.section_masters().expect("iwa masters");
    assert_eq!(masters.len(), 2);
    let m0 = &masters[&sections[0].section_id];
    assert!(m0.different_left_right);
    assert_eq!(m0.first_page_header.left.template, "Cover Header");
    assert_eq!(m0.odd_recto_header.left.template, "Preface Odd");
    assert_eq!(m0.even_verso_header.left.template, "Preface Even");
    assert_eq!(m0.numbering.start_mode, PageNumberStartMode::RestartAt(1));
    assert_eq!(m0.numbering.format, PageNumberFormat::RomanLower);

    let m1 = &masters[&sections[1].section_id];
    assert!(!m1.match_previous_section);
    assert_eq!(m1.odd_recto_header.left.template, "Chapter Two");
    assert_eq!(m1.odd_recto_footer.left.template, "Page {page}");
    assert_eq!(m1.numbering.start_mode, PageNumberStartMode::RestartAt(10));
    assert_eq!(m1.numbering.format, PageNumberFormat::Arabic);
}

#[test]
fn grouped_nested_drawables_line_drawables_and_master_groups_migration() {
    let xml = wrap_pages09_doc(
        "<sf:stylesheet sfa:ID=\"SS-D\"><sf:styles>\
           <sf:graphic-style sfa:ID=\"GS-LINE\" sf:ident=\"gs-line\"><sf:property-map>\
             <sf:stroke><sf:stroke sf:width=\"2.5\"><sf:color xsi:type=\"sfa:device-cmyk-color-type\" sfa:c=\"1\" sfa:m=\"0\" sfa:y=\"1\" sfa:k=\"0\"/></sf:stroke></sf:stroke>\
             <sf:tailLineEnd><sf:line-end sfa:ID=\"LE-1\"/></sf:tailLineEnd>\
           </sf:property-map></sf:graphic-style>\
         </sf:styles></sf:stylesheet>\
         <sl:drawables>\
           <sl:master-groups>\
             <sl:section-drawables sl:name=\"section-style-0\" sl:page-start=\"0\">\
               <sl:backgroundmaster-group>\
                 <sf:drawable-shape sfa:ID=\"BG-WM\">\
                   <sf:geometry><sf:size sfa:w=\"300\" sfa:h=\"40\"/><sf:position sfa:x=\"120\" sfa:y=\"350\"/></sf:geometry>\
                   <sf:text><sf:text-storage><sf:text-body><sf:p>CONFIDENTIAL</sf:p></sf:text-body></sf:text-storage></sf:text>\
                 </sf:drawable-shape>\
               </sl:backgroundmaster-group>\
               <sl:foregroundmaster-group>\
                 <sf:line sfa:ID=\"FG-RULE\">\
                   <sf:style><sf:graphic-style-ref sfa:IDREF=\"GS-LINE\"/></sf:style>\
                   <sf:head sfa:x=\"72\" sfa:y=\"60\"/>\
                   <sf:tail sfa:x=\"520\" sfa:y=\"60\"/>\
                 </sf:line>\
               </sl:foregroundmaster-group>\
             </sl:section-drawables>\
           </sl:master-groups>\
           <sl:page-group sl:page=\"1\">\
             <sf:group sfa:ID=\"G-OUTER\">\
               <sf:geometry><sf:position sfa:x=\"100\" sfa:y=\"50\"/></sf:geometry>\
               <sf:group sfa:ID=\"G-INNER\">\
                 <sf:geometry><sf:position sfa:x=\"20\" sfa:y=\"30\"/></sf:geometry>\
                 <sf:drawable-shape sfa:ID=\"SH-NESTED\">\
                   <sf:geometry><sf:size sfa:w=\"90\" sfa:h=\"45\"/><sf:position sfa:x=\"10\" sfa:y=\"15\"/></sf:geometry>\
                   <sf:text><sf:text-storage><sf:text-body><sf:p>Nested Box</sf:p></sf:text-body></sf:text-storage></sf:text>\
                 </sf:drawable-shape>\
               </sf:group>\
             </sf:group>\
             <sf:line sfa:ID=\"LINE-DIAG\">\
               <sf:style><sf:graphic-style-ref sfa:IDREF=\"GS-LINE\"/></sf:style>\
               <sf:head sfa:x=\"50\" sfa:y=\"120\"/>\
               <sf:tail sfa:x=\"250\" sfa:y=\"160\"/>\
             </sf:line>\
           </sl:page-group>\
         </sl:drawables>\
         <sf:text-storage><sf:text-body><sf:section><sf:layout>\
           <sf:p>Body</sf:p>\
         </sf:layout></sf:section></sf:text-body></sf:text-storage>",
    );
    let doc09 =
        parse_pages09_xml(&xml, &SecurityBudget::strict_default()).expect("parse drawables");
    assert_eq!(doc09.floating_shapes.len(), 2);
    let nested = doc09
        .floating_shapes
        .iter()
        .find(|s| s.id == "SH-NESTED")
        .expect("SH-NESTED");
    assert!((nested.x_pt - 130.0).abs() < 0.01);
    assert!((nested.y_pt - 95.0).abs() < 0.01);
    assert!(!nested.is_master);

    let diag = doc09
        .floating_shapes
        .iter()
        .find(|s| s.id == "LINE-DIAG")
        .expect("LINE-DIAG");
    assert!((diag.x_pt - 50.0).abs() < 0.01);
    assert!((diag.y_pt - 120.0).abs() < 0.01);
    assert!((diag.width_pt - 200.0).abs() < 0.01);
    assert!((diag.height_pt - 40.0).abs() < 0.01);
    assert_eq!(
        diag.bezier_path.as_deref(),
        Some("M 0.000 0.000 L 200.000 40.000")
    );

    assert_eq!(doc09.master_shapes.len(), 2);
    let bg_wm = doc09
        .master_shapes
        .iter()
        .find(|s| s.id == "BG-WM")
        .expect("BG-WM");
    assert!(bg_wm.is_master && bg_wm.is_background_master);
    assert_eq!(bg_wm.master_section_ref.as_deref(), Some("section-style-0"));

    let fg_rule = doc09
        .master_shapes
        .iter()
        .find(|s| s.id == "FG-RULE")
        .expect("FG-RULE");
    assert!(fg_rule.is_master && !fg_rule.is_background_master);
    assert!((fg_rule.width_pt - 448.0).abs() < 0.01);
    assert!((fg_rule.height_pt - 0.0).abs() < 0.01);

    let mut iwa = migrate_pages09_to_iwa(&doc09).expect("migrate drawables");
    let shapes = iwa.floating_shapes().expect("iwa shapes");
    assert_eq!(shapes.len(), 4);
    let iwa_nested = shapes
        .iter()
        .find(|s| s.text.contains("Nested Box"))
        .expect("iwa nested");
    assert!((iwa_nested.x_pt - 130.0).abs() < 0.01);
    assert!((iwa_nested.y_pt - 95.0).abs() < 0.01);

    let iwa_wm = shapes
        .iter()
        .find(|s| s.text.contains("CONFIDENTIAL"))
        .expect("iwa watermark");
    let iwa_rule = shapes
        .iter()
        .find(|s| (s.width_pt - 448.0).abs() < 0.01)
        .expect("iwa horizontal rule");
    assert!(iwa_wm.z_order < iwa_nested.z_order);
    assert!(iwa_nested.z_order < iwa_rule.z_order);
    assert!((iwa_rule.height_pt - 1.0).abs() < 0.01);
    assert!(iwa_rule.tail_arrow);
    assert_eq!(
        iwa_rule.stroke_color,
        Some(RgbaColor {
            r: 0,
            g: 255,
            b: 0,
            a: 255,
        })
    );
}

#[test]
fn adversarial_fail_closed_group_cycle_dag_amplification_and_style_ref_cycle() {
    let budget = SecurityBudget::strict_default();

    let cyclic_group_xml = wrap_pages09_doc(
        "<sl:drawables><sl:page-group sl:page=\"1\">\
           <sf:group sfa:ID=\"G-CYC\">\
             <sf:group-ref sfa:IDREF=\"G-CYC\"/>\
           </sf:group>\
         </sl:page-group></sl:drawables>",
    );
    let cyc_err = parse_pages09_xml(&cyclic_group_xml, &budget).unwrap_err();
    assert!(
        matches!(cyc_err, Legacy09Error::Budget(_)),
        "cyclic group-ref must fail closed with Budget error, got {cyc_err:?}"
    );

    let mut dag_groups = String::new();
    for lvl in 0..16usize {
        let next = lvl + 1;
        dag_groups.push_str(&format!(
            "<sf:group sfa:ID=\"G-{lvl}\"><sf:group-ref sfa:IDREF=\"G-{next}\"/><sf:group-ref sfa:IDREF=\"G-{next}\"/></sf:group>"
        ));
    }
    dag_groups.push_str(
        "<sf:group sfa:ID=\"G-16\"><sf:drawable-shape sfa:ID=\"LEAF\"><sf:geometry><sf:size sfa:w=\"10\" sfa:h=\"10\"/><sf:position sfa:x=\"0\" sfa:y=\"0\"/></sf:geometry></sf:drawable-shape></sf:group>",
    );
    let dag_xml = wrap_pages09_doc(&format!(
        "<sl:drawables><sl:page-group sl:page=\"1\">{dag_groups}</sl:page-group></sl:drawables>"
    ));
    let tight_nodes = SecurityBudget::strict_default().with_max_xml_nodes(500);
    let dag_err = parse_pages09_xml(&dag_xml, &tight_nodes).unwrap_err();
    assert!(
        matches!(dag_err, Legacy09Error::Budget(_)),
        "exponential group-ref DAG must fail closed with Budget error, got {dag_err:?}"
    );

    let cyclic_style_ref_xml = wrap_pages09_doc(
        "<sf:stylesheet sfa:ID=\"SS-CYC\"><sf:styles>\
           <sf:sectionstyle-ref sfa:ID=\"SR-A\" sfa:IDREF=\"SR-B\"/>\
           <sf:sectionstyle-ref sfa:ID=\"SR-B\" sfa:IDREF=\"SR-A\"/>\
         </sf:styles></sf:stylesheet>",
    );
    let sref_err = parse_pages09_xml(&cyclic_style_ref_xml, &budget).unwrap_err();
    assert!(
        matches!(sref_err, Legacy09Error::Budget(_)),
        "cyclic sectionstyle-ref must fail closed with Budget error, got {sref_err:?}"
    );

    let mut many_tabs = String::new();
    for idx in 0..100usize {
        many_tabs.push_str(&format!(
            "<sf:tabstop sf:pos=\"{}\" sf:align=\"left\"/>",
            idx * 5
        ));
    }
    let tabs_xml = wrap_pages09_doc(&format!(
        "<sf:stylesheet><sf:styles><sf:paragraphstyle sfa:ID=\"PS-TABS\"><sf:property-map>\
         <sf:tabs><sf:tabs>{many_tabs}</sf:tabs></sf:tabs>\
         </sf:property-map></sf:paragraphstyle></sf:styles></sf:stylesheet>"
    ));
    let tabs_doc = parse_pages09_xml(&tabs_xml, &budget).expect("capped tabs");
    assert_eq!(tabs_doc.para_styles["PS-TABS"].tabs.len(), 64);
}

#[test]
fn real_native_wp_legacy09_and_tika_fixtures_decode_section_styles_and_prototypes() {
    let budget = SecurityBudget::strict_default();

    let leg09_bytes =
        std::fs::read(repo_root().join("fixtures/samples/native_pages/native_wp_legacy09.pages"))
            .expect("read native_wp_legacy09");
    let leg09 = open_pages09_zip_bytes(&leg09_bytes, &budget).expect("parse native_wp_legacy09");
    assert!(leg09
        .resolve_section_style("section-style-default")
        .is_some());
    assert!(leg09.resolve_section_style("section-style-0").is_some());
    assert!(leg09
        .para_styles
        .values()
        .any(|p| p.line_spacing_mode == Some(LineSpacingMode::Multiple(1.2))));
    assert!(leg09
        .para_styles
        .values()
        .any(|p| p.border_sides == Some(1)));
    let _ = migrate_pages09_to_iwa(&leg09).expect("migrate native_wp_legacy09");

    let tika_bytes = std::fs::read(
        repo_root().join("fixtures/samples/apache_tika/testPagesHeadersFootersAlphaLower.pages"),
    )
    .expect("read tika alpha lower");
    let tika = open_pages09_zip_bytes(&tika_bytes, &budget).expect("parse tika alpha lower");
    assert!(tika.resolve_section_style("section-style-368").is_some());
    assert_eq!(tika.footnotes.len(), 3);
    assert_eq!(tika.header_text, "THIS IS SOME HEADER TEXT");
}
