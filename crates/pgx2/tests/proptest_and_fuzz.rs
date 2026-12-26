#![forbid(unsafe_code)]

//! Deterministic zero-3P property-based shrinking suite, structured binary mutation fuzzer
//! (IWA, Snappy, ZIP, Pages '09 XML, UTF-16 rank/select, Calc formulas), and compile-time
//! `Send + Sync` thread-safety assertions.

use pgx2::{DocumentBuilder, Dpi, Editor, Utf16Offset};
use pgx2_calc::parse_formula_ast;
use pgx2_container::{inflate_raw_deflate, read_zip_entries, write_stored_zip, PagesPackage};
use pgx2_contracts::{BudgetViolation, SecurityBudget};
use pgx2_crypto::{
    aes128_cbc_decrypt_pkcs7, aes128_cbc_encrypt_pkcs7, decrypt_iwpv2_member,
    decrypt_iwpv2_member_with_password, encrypt_iwpv2_member_seeded,
};
use pgx2_edit::BitRankUtfIndex;
use pgx2_font::FontRegistry;
use pgx2_legacy09::{open_pages09_zip_bytes, parse_pages09_xml};
use pgx2_model::PagesDocument;
use pgx2_query::BlockMaxWandCorpusIndex;
use pgx2_snappy::{compress_iwa_chunks, decompress_iwa_chunks, DEFAULT_MAX_STREAM_BYTES};
use pgx2_wire::{
    decode_iwa_objects, decode_zigzag_i64, encode_iwa_objects, encode_zigzag_i64, ArchiveObject,
    RawMessage,
};

struct SplitMix64(u64);

impl SplitMix64 {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn next_usize(&mut self, bound: usize) -> usize {
        if bound == 0 {
            return 0;
        }
        (self.next_u64() as usize) % bound
    }

    fn next_bytes(&mut self, max_len: usize) -> Vec<u8> {
        let len = self.next_usize(max_len + 1);
        let mut out = Vec::with_capacity(len);
        for _ in 0..len {
            out.push((self.next_u64() & 0xFF) as u8);
        }
        out
    }

    fn next_unicode_string(&mut self, max_chars: usize) -> String {
        const ALPHABET: &[char] = &[
            'a', 'Z', '0', ' ', '\n', '\t', '한', '글', '가', '힣', '日', '中', '😀', '🚀', '👩',
            'é', 'ß', 'א', 'ع', '\u{00A0}',
        ];
        let len = self.next_usize(max_chars + 1);
        let mut s = String::with_capacity(len * 3);
        for _ in 0..len {
            s.push(ALPHABET[self.next_usize(ALPHABET.len())]);
        }
        s
    }
}

fn shrink_bytes<F>(mut input: Vec<u8>, mut still_fails: F) -> Vec<u8>
where
    F: FnMut(&[u8]) -> bool,
{
    let mut step = input.len() / 2;
    while step > 0 {
        let mut idx = 0usize;
        let mut reduced = false;
        while idx + step <= input.len() {
            let mut cand = Vec::with_capacity(input.len() - step);
            cand.extend_from_slice(&input[..idx]);
            cand.extend_from_slice(&input[idx + step..]);
            if still_fails(&cand) {
                input = cand;
                reduced = true;
            } else {
                idx += step;
            }
        }
        if !reduced {
            step /= 2;
        }
    }
    for i in 0..input.len() {
        while input[i] > 0 {
            let prev = input[i];
            let cand_val = prev / 2;
            input[i] = cand_val;
            if !still_fails(&input) {
                input[i] = prev;
                break;
            }
        }
    }
    input
}

fn assert_property_bytes<F>(name: &str, seed: u64, cases: usize, max_len: usize, mut prop: F)
where
    F: FnMut(&[u8]) -> bool,
{
    let mut rng = SplitMix64::new(seed);
    for case in 0..cases {
        let sample = rng.next_bytes(max_len);
        if !prop(&sample) {
            let minimal = shrink_bytes(sample, |c| !prop(c));
            panic!(
                "property '{}' failed on case {} (seed={:#x}); minimal counterexample ({} bytes): {:?}",
                name,
                case,
                seed,
                minimal.len(),
                minimal
            );
        }
    }
}

fn mutate_bytes(base: &[u8], rng: &mut SplitMix64) -> Vec<u8> {
    let mut buf = base.to_vec();
    let ops = 1 + rng.next_usize(6);
    for _ in 0..ops {
        match rng.next_usize(5) {
            0 if !buf.is_empty() => {
                let idx = rng.next_usize(buf.len());
                buf[idx] ^= 1u8 << (rng.next_usize(8) as u32);
            }
            1 if !buf.is_empty() => {
                let idx = rng.next_usize(buf.len());
                buf[idx] = (rng.next_u64() & 0xFF) as u8;
            }
            2 if buf.len() > 2 => {
                let cut = rng.next_usize(buf.len());
                buf.truncate(cut);
            }
            3 => {
                let idx = rng.next_usize(buf.len() + 1);
                buf.insert(idx, (rng.next_u64() & 0xFF) as u8);
            }
            _ if buf.len() >= 4 => {
                let a = rng.next_usize(buf.len() - 1);
                let b = (a + 1 + rng.next_usize(16)).min(buf.len());
                buf.drain(a..b);
            }
            _ => {}
        }
    }
    buf
}

fn assert_send<T: Send>() {}
fn assert_sync<T: Sync>() {}

#[test]
fn compile_time_send_sync_invariants() {
    assert_send::<SecurityBudget>();
    assert_sync::<SecurityBudget>();
    assert_send::<BudgetViolation>();
    assert_sync::<BudgetViolation>();
    assert_send::<PagesPackage>();
    assert_sync::<PagesPackage>();
    assert_send::<PagesDocument>();
    assert_sync::<PagesDocument>();
    assert_send::<FontRegistry>();
    assert_sync::<FontRegistry>();
    assert_send::<BitRankUtfIndex>();
    assert_sync::<BitRankUtfIndex>();
    assert_send::<BlockMaxWandCorpusIndex>();
    assert_sync::<BlockMaxWandCorpusIndex>();
    assert_send::<Editor>();
}

#[test]
fn shrinker_finds_minimal_counterexample_deterministically() {
    let big = vec![9, 8, 7, 42, 6, 5, 4, 3, 2];
    let min = shrink_bytes(big, |b| b.contains(&42));
    assert_eq!(min, vec![42]);
}

#[test]
fn property_snappy_iwa_roundtrip_all_sizes_and_patterns() {
    assert_property_bytes("snappy_roundtrip", 0x51A9_9001, 250, 4096, |raw| {
        let comp = compress_iwa_chunks(raw);
        match decompress_iwa_chunks(&comp, DEFAULT_MAX_STREAM_BYTES) {
            Ok(dec) => dec == raw,
            Err(_) => false,
        }
    });
}

#[test]
fn property_wire_zigzag_and_archive_object_bijection() {
    let mut rng = SplitMix64::new(0x71EE_0002);
    for _ in 0..1000 {
        let v = rng.next_u64() as i64;
        assert_eq!(decode_zigzag_i64(encode_zigzag_i64(v)), v);
    }
    assert_property_bytes("iwa_archive_roundtrip", 0x71EE_0003, 150, 512, |payload| {
        let mut msg = RawMessage::default();
        msg.set_varint(1, payload.len() as u64);
        msg.set_bytes(2, payload.to_vec());
        let obj = ArchiveObject::new_single(pgx2_wire::ObjectId(777), 1001, vec![1, 0, 5], msg);
        let encoded = encode_iwa_objects(std::slice::from_ref(&obj));
        match decode_iwa_objects(&encoded) {
            Ok(decoded) => decoded.len() == 1 && decoded[0].id == obj.id,
            Err(_) => false,
        }
    });
}

#[test]
fn property_bitrank_utf16_utf8_exact_oracle() {
    let mut rng = SplitMix64::new(0xB17A_0004);
    for _ in 0..250 {
        let s = rng.next_unicode_string(180);
        let idx = BitRankUtfIndex::build(&s);
        let mut u16_pos = 0u32;
        for (u8_pos, ch) in s.char_indices() {
            let mapped = idx.to_utf8(Utf16Offset(u16_pos)).ok();
            assert_eq!(mapped.map(|x| x.0), Some(u8_pos));
            u16_pos += ch.len_utf16() as u32;
        }
        assert_eq!(idx.total_utf16().0, u16_pos);
    }
}

#[test]
fn property_zip_and_iwpv2_crypto_roundtrip_and_tamper_rejection() {
    assert_property_bytes("zip_and_aes_roundtrip", 0xC107_0005, 80, 1024, |raw| {
        let key = [0x42u8; 16];
        let iv = [0x19u8; 16];
        let ct = aes128_cbc_encrypt_pkcs7(&key, &iv, raw);
        if aes128_cbc_decrypt_pkcs7(&key, &iv, &ct).ok().as_deref() != Some(raw) {
            return false;
        }
        let Ok(zip) = write_stored_zip(&[("Index/Test.bin".to_string(), raw.to_vec())]) else {
            return false;
        };
        match read_zip_entries(&zip) {
            Ok(entries) => entries.len() == 1 && entries[0].1 == raw,
            Err(_) => false,
        }
    });

    let key = [0x5Au8; 16];
    let seed = [0x33u8; 32];
    let pt = b"Confidential host shell IWPV2 payload 0123456789";
    let password = b"fuzz-pass";
    let enc = encrypt_iwpv2_member_seeded(&key, password, pt, "Index/Document.iwa", &seed);
    assert_eq!(
        decrypt_iwpv2_member_with_password(&key, Some(password), &enc).expect("decrypt iwpv2"),
        pt
    );
    assert!(decrypt_iwpv2_member(&key, &enc).is_err());
    let mut tampered = enc.clone();
    let last = tampered.len() - 1;
    tampered[last] ^= 0x01;
    assert!(decrypt_iwpv2_member_with_password(&key, Some(password), &tampered).is_err());
}

#[test]
fn structured_mutation_fuzz_snappy_iwa_zip_deflate_legacy09_never_panics() {
    let budget = SecurityBudget::strict_default();
    let mut rng = SplitMix64::new(0xF022_2026);

    let seed_doc = DocumentBuilder::a4_korean()
        .heading1("Fuzz Seed")
        .paragraph("Body paragraph with 한글 and Emoji 🚀")
        .build_editor()
        .expect("build seed doc")
        .flush_and_save_pages_bytes()
        .expect("save seed doc");

    let seed_snappy = compress_iwa_chunks(b"hello world snappy seed data 1234567890");
    let seed_xml = r#"<?xml version="1.0"?><sl:document sl:version="92008102400"><sf:text-body><sf:p>Hi</sf:p></sf:text-body></sl:document>"#;

    for _ in 0..200 {
        let m_snappy = mutate_bytes(&seed_snappy, &mut rng);
        let _ = decompress_iwa_chunks(&m_snappy, 2 * 1024 * 1024);

        let m_iwa = mutate_bytes(&seed_snappy, &mut rng);
        let _ = decode_iwa_objects(&m_iwa);

        let m_deflate = rng.next_bytes(256);
        let _ = inflate_raw_deflate(&m_deflate, 256, 256 * 1024);

        let m_zip = mutate_bytes(&seed_doc, &mut rng);
        let _ = Editor::open_bytes_with_budget(&m_zip, &budget);
        let _ = open_pages09_zip_bytes(&m_zip, &budget);

        let m_xml_bytes = mutate_bytes(seed_xml.as_bytes(), &mut rng);
        if let Ok(xml_str) = std::str::from_utf8(&m_xml_bytes) {
            let _ = parse_pages09_xml(xml_str, &budget);
        }
    }

    let formulas = [
        "=SUM(1,2,3)",
        "=IF(1<2, 10*5, 0)",
        "=AVERAGE(10,20,30)",
        "=(((((1+2",
        "=1/0",
        "=UPPER(\"pgx2\")",
    ];
    for f in &formulas {
        let _ = parse_formula_ast(f, &budget);
    }

    let mut ed = Editor::open_bytes_with_budget(&seed_doc, &budget).expect("open seed");
    let (scene, _) = ed.layout(Dpi::Css96).expect("layout seed");
    assert_eq!(scene.pages.len(), 1);
}
