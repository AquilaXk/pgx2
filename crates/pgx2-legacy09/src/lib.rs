#![forbid(unsafe_code)]

//! Legacy `'09` `.pages` XML (`index.xml.gz`) parser, GZIP codec, and bidirectional IWA bridge.

mod bridge;
mod gzip;
mod model09;
mod model09_parse;
mod model09_types;
mod writer09;
mod xml_arena;

#[doc(hidden)]
pub use bridge::{export_iwa_to_pages09, migrate_pages09_to_iwa};
#[doc(hidden)]
pub use gzip::{deflate_compress_fast, gunzip_bytes, gzip_compress_bytes, GzipError};
#[doc(hidden)]
pub use model09::{open_pages09_dir, open_pages09_zip_bytes, Pages09Document};
#[doc(hidden)]
pub use model09::{
    parse_pages09_xml, Pages09Cell, Pages09CharStyle, Pages09Chart, Pages09Equation,
    Pages09FloatingShape, Pages09Footnote, Pages09GraphicStyle, Pages09Inline, Pages09InlineImage,
    Pages09LayoutBlock, Pages09LayoutStyle, Pages09ListStyle, Pages09Metadata, Pages09ParaStyle,
    Pages09Paragraph, Pages09PrintInfo, Pages09Section, Pages09SectionStyle, Pages09TabStop,
    Pages09Table,
};
#[doc(hidden)]
pub use writer09::{write_pages09_xml, write_pages09_zip_bytes};
#[doc(hidden)]
pub use xml_arena::{
    escape_xml_attr, escape_xml_text, unescape_xml_entities, NodeId, XmlArena, XmlAttr,
    XmlNodeKind, XmlParseError,
};

use pgx2_container::ContainerError;
use pgx2_contracts::BudgetViolation;
use pgx2_model::ModelError;
use std::fmt;

mod facade_exports {
    use super::*;

    #[non_exhaustive]
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Legacy09Error {
        MissingIndexXml,
        InvalidUtf8Xml,
        NotPages09Document,
        Gzip(GzipError),
        Xml(XmlParseError),
        Container(ContainerError),
        Model(ModelError),
        Budget(BudgetViolation),
        Io(String),
    }

    impl Legacy09Error {
        pub const fn code(&self) -> &'static str {
            match self {
                Legacy09Error::MissingIndexXml => "PGX2-L001",
                Legacy09Error::InvalidUtf8Xml => "PGX2-L002",
                Legacy09Error::NotPages09Document => "PGX2-L003",
                Legacy09Error::Gzip(_) => "PGX2-L004",
                Legacy09Error::Xml(_) => "PGX2-L005",
                Legacy09Error::Container(_) => "PGX2-L006",
                Legacy09Error::Model(_) => "PGX2-L007",
                Legacy09Error::Budget(_) => "PGX2-L008",
                Legacy09Error::Io(_) => "PGX2-L009",
            }
        }
    }

    impl fmt::Display for Legacy09Error {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            match self {
                Self::MissingIndexXml => {
                    write!(
                        f,
                        "[{}] missing index.xml / index.xml.gz in legacy '09 package",
                        self.code()
                    )
                }
                Self::InvalidUtf8Xml => {
                    write!(f, "[{}] invalid UTF-8 in legacy '09 XML", self.code())
                }
                Self::NotPages09Document => {
                    write!(
                        f,
                        "[{}] XML root is not a legacy '09 .pages document",
                        self.code()
                    )
                }
                Self::Gzip(e) => write!(f, "[{}] gzip error: {}", self.code(), e),
                Self::Xml(e) => write!(f, "[{}] XML parse error: {}", self.code(), e),
                Self::Container(e) => write!(f, "[{}] container error: {}", self.code(), e),
                Self::Model(e) => write!(f, "[{}] model error: {}", self.code(), e),
                Self::Budget(b) => write!(f, "[{}] security budget violation: {}", self.code(), b),
                Self::Io(msg) => write!(f, "[{}] I/O error: {}", self.code(), msg),
            }
        }
    }

    impl std::error::Error for Legacy09Error {
        fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
            match self {
                Self::Gzip(e) => Some(e),
                Self::Xml(e) => Some(e),
                Self::Container(e) => Some(e),
                Self::Model(e) => Some(e),
                Self::Budget(b) => Some(b),
                _ => None,
            }
        }
    }
}

pub use facade_exports::Legacy09Error;

#[cfg(test)]
mod tests {
    use super::*;
    use pgx2_contracts::SecurityBudget;
    use pgx2_model::ColumnLayoutSpec;

    #[test]
    fn swar_deflate_and_rfc1952_gzip_roundtrip_large_korean_xml() {
        let sample = "<sl:document><sf:p>순수 Rust Pages '09 index.xml.gz SWAR LZ77 압축 및 복원 검증 문단입니다!</sf:p></sl:document>\n"
            .repeat(600);
        let gz = gzip_compress_bytes(sample.as_bytes());
        assert!(gz.len() < sample.len() / 10);
        let restored = gunzip_bytes(&gz, &SecurityBudget::strict_default()).unwrap();
        assert_eq!(restored, sample.as_bytes());
    }

    #[test]
    fn official_iwork_programming_guide_xml_parses_and_migrates_to_modern_iwa() {
        let mut xml = String::new();
        xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        xml.push_str("<sl:document xmlns:sfa=\"http://developer.apple.com/namespaces/sfa\" xmlns:sf=\"http://developer.apple.com/namespaces/sf\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xmlns:sl=\"http://developer.apple.com/namespaces/sl\" sl:version=\"72007061400\">\n");
        xml.push_str("  <sf:metadata><sf:title><sf:string sfa:string=\"Legacy '09 Guide Sample\"/></sf:title></sf:metadata>\n");
        xml.push_str("  <sl:slprint-info sfa:ID=\"SLPrintInfo-0\" sl:page-width=\"612\" sl:page-height=\"792\" sl:page-scale=\"1\">\n");
        xml.push_str("    <sf:page-margins sfa:ID=\"SFWPMargins-0\" sf:top=\"72\" sf:left=\"72\" sf:bottom=\"72\" sf:right=\"72\" sf:header=\"36\" sf:footer=\"43.2\"/>\n");
        xml.push_str("  </sl:slprint-info>\n");
        xml.push_str("  <sf:stylesheet sfa:ID=\"SFSStylesheet-1\"><sf:styles>\n");
        xml.push_str("    <sf:paragraphstyle sfa:ID=\"paragraph-style-32\" sf:ident=\"paragraph-style-default\" sf:name=\"Body\"/>\n");
        xml.push_str("    <sf:paragraphstyle sfa:ID=\"SFWPParagraphStyle-H1\" sf:ident=\"paragraph-style-heading-1\" sf:name=\"Heading 1\"/>\n");
        xml.push_str("    <sf:characterstyle sfa:ID=\"SFWPCharacterStyle-5\" sf:ident=\"char-bold\"><sf:property-map><sf:bold><sf:number sfa:number=\"1\" sfa:type=\"c\"/></sf:bold></sf:property-map></sf:characterstyle>\n");
        xml.push_str("    <sf:layoutstyle sfa:ID=\"SFWPLayoutStyle-2Col\" sf:ident=\"layout-2col\"><sf:property-map><sf:columns><sf:columns sf:equal-columns=\"true\" sf:number-of-columns=\"2\" sf:equal-column-gap=\"18\"/></sf:columns><sf:columnRule><sf:number sfa:number=\"1\" sfa:type=\"c\"/></sf:columnRule></sf:property-map></sf:layoutstyle>\n");
        xml.push_str("    <sf:graphic-style sfa:ID=\"SFDGraphicStyle-Box\" sf:ident=\"box-style\"><sf:property-map><sf:fill><sf:color xsi:type=\"sfa:calibrated-rgb-color-type\" sfa:r=\"0.98\" sfa:g=\"0.97\" sfa:b=\"0.88\" sfa:a=\"1\"/></sf:fill><sf:shadow><sf:shadow sf:angle=\"45\" sf:offset=\"4\" sf:radius=\"6\" sf:opacity=\"0.5\"/></sf:shadow></sf:property-map></sf:graphic-style>\n");
        xml.push_str("  </sf:styles></sf:stylesheet>\n");
        xml.push_str("  <sl:drawables><sl:page-group sl:page=\"0\">\n");
        xml.push_str("    <sf:drawable-shape sfa:ID=\"SLShapeInfo-2\" sfa:sfclass=\"shape\">\n");
        xml.push_str("      <sf:geometry sfa:ID=\"SFDAffineGeometry-11\" sf:angle=\"0\"><sf:naturalSize sfa:w=\"140\" sfa:h=\"70\"/><sf:size sfa:w=\"140\" sfa:h=\"70\"/><sf:position sfa:x=\"220\" sfa:y=\"160\"/></sf:geometry>\n");
        xml.push_str("      <sf:style><sf:graphic-style-ref sfa:IDREF=\"SFDGraphicStyle-Box\"/></sf:style>\n");
        xml.push_str("      <sf:text><sf:text-storage sfa:ID=\"SFWPStorage-22\" sf:kind=\"textbox\"><sf:stylesheet-ref sfa:IDREF=\"SFSStylesheet-1\"/><sf:text-body><sf:layout sf:style=\"layout-style-default\"><sf:p sf:style=\"paragraph-style-32\">Pages 09 Floating Callout</sf:p></sf:layout></sf:text-body></sf:text-storage></sf:text>\n");
        xml.push_str("    </sf:drawable-shape>\n");
        xml.push_str("  </sl:page-group></sl:drawables>\n");
        xml.push_str("  <sf:text-storage sf:kind=\"body\" sfa:ID=\"SFWPStorage-8\">\n");
        xml.push_str("    <sf:stylesheet-ref sfa:IDREF=\"SFSStylesheet-1\"/>\n");
        xml.push_str("    <sf:attachments>\n");
        xml.push_str("      <sf:attachment sfa:ID=\"SLTabular-1\" sfa:sfclass=\"\" sf:kind=\"tabular-attachment\"><sf:tabular-info><sf:tabular-model sfa:ID=\"TM-1\" sf:name=\"Metrics\" sf:num-header-rows=\"1\"><sf:grid sf:numcols=\"2\" sf:numrows=\"2\"><sf:columns><sf:grid-column sf:width=\"150\"/><sf:grid-column sf:width=\"120\"/></sf:columns><sf:rows><sf:grid-row sf:height=\"24\"/><sf:grid-row sf:height=\"24\"/></sf:rows><sf:datasource><sf:t sf:col=\"0\" sf:row=\"0\" sf:v=\"Metric\"/><sf:t sf:col=\"1\" sf:row=\"0\" sf:v=\"Value\"/><sf:t sf:col=\"0\" sf:row=\"1\" sf:v=\"Throughput\"/><sf:n sf:col=\"1\" sf:row=\"1\" sf:v=\"42.5\"/></sf:datasource></sf:grid></sf:tabular-model></sf:tabular-info></sf:attachment>\n");
        xml.push_str("    </sf:attachments>\n");
        xml.push_str("    <sf:footnotes><sf:text-storage sfa:ID=\"SFWPStorage-7\" sf:kind=\"footnote\"><sf:stylesheet-ref sfa:IDREF=\"SFSStylesheet-1\"/><sf:text-body><sf:p sf:style=\"kSFWPFootnoteTextStyleIdentifier\"><sf:footnote-mark sf:mark=\"1\"/> Legacy 09 footnote body.<sf:footnotebr/></sf:p></sf:text-body></sf:text-storage></sf:footnotes>\n");
        xml.push_str("    <sf:text-body>\n");
        xml.push_str("      <sf:section sf:name=\"Chapter 1\" sf:style=\"section-style-0\">\n");
        xml.push_str("        <sf:layout sf:style=\"SFWPLayoutStyle-2Col\">\n");
        xml.push_str(
            "          <sf:p sf:style=\"SFWPParagraphStyle-H1\">Chapter 1 Heading<sf:br/></sf:p>\n",
        );
        xml.push_str("          <sf:p sf:style=\"paragraph-style-32\">Second paragraph with <sf:span sf:style=\"SFWPCharacterStyle-5\">bold character</sf:span>, a <sf:link href=\"https://apple.com\">link</sf:link>, and footnote<sf:footnote sf:index=\"0\" sf:autonumber=\"YES\"/>.<sf:br/></sf:p>\n");
        xml.push_str("          <sf:p sf:style=\"paragraph-style-32\"><sf:attachment-ref sfa:IDREF=\"SLTabular-1\" sf:kind=\"tabular-attachment\"/><sf:br/></sf:p>\n");
        xml.push_str("        </sf:layout>\n");
        xml.push_str("      </sf:section>\n");
        xml.push_str("    </sf:text-body>\n");
        xml.push_str("  </sf:text-storage>\n");
        xml.push_str("</sl:document>\n");

        let budget = SecurityBudget::strict_default();
        let doc09 = parse_pages09_xml(&xml, &budget).unwrap();
        assert_eq!(doc09.metadata.title, "Legacy '09 Guide Sample");
        assert_eq!(doc09.print_info.page_width_pt, 612.0);
        assert_eq!(doc09.footnotes.len(), 1);
        assert_eq!(doc09.tables.len(), 1);
        assert_eq!(doc09.floating_shapes.len(), 1);

        let mut iwa_doc = migrate_pages09_to_iwa(&doc09).unwrap();
        assert_eq!(iwa_doc.page_setup().unwrap().page_width_pt, 612.0);
        assert_eq!(
            iwa_doc.sections().unwrap()[0].columns,
            ColumnLayoutSpec::equal(2, 18.0)
        );
        assert_eq!(
            iwa_doc.footnotes().unwrap()[0].text,
            "Legacy 09 footnote body."
        );
        assert_eq!(iwa_doc.hyperlinks().unwrap()[0].url, "https://apple.com");
        assert_eq!(iwa_doc.tables().unwrap().len(), 1);
        assert_eq!(iwa_doc.floating_shapes().unwrap().len(), 1);

        let exported09 = export_iwa_to_pages09(&mut iwa_doc).unwrap();
        let zip09 = write_pages09_zip_bytes(&exported09, true).unwrap();
        let reopened09 = open_pages09_zip_bytes(&zip09, &budget).unwrap();
        assert_eq!(reopened09.footnotes.len(), 1);
        assert_eq!(reopened09.tables.len(), 1);
        assert_eq!(reopened09.floating_shapes.len(), 1);
    }
}
