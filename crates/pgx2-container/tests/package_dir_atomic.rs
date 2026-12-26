#![forbid(unsafe_code)]

//! Tests for atomic `.pages/` package-directory writing and fail-closed boundary guards.

use pgx2_container::{
    ComponentSlot, ContainerError, ContainerTopology, PagesPackage, MAX_DIR_WALK_DEPTH,
};
use pgx2_contracts::SecurityBudget;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_test_root(label: &str) -> PathBuf {
    let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "pgx2_pkg_dir_test_{}_{}_{}",
        label,
        std::process::id(),
        seq
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp test root");
    dir
}

fn minimal_package() -> PagesPackage {
    let mut pkg = PagesPackage::new(ContainerTopology::PackageDirectory);
    pkg.iwa_components.insert(
        "Index/Document.iwa".to_string(),
        ComponentSlot::Clean(vec![0x00, 0x04, 0x00, 0x00, 1, 2, 3, 4]),
    );
    pkg.iwa_components.insert(
        "Index/Tables/Tile-1.iwa".to_string(),
        ComponentSlot::Clean(vec![0x00, 0x02, 0x00, 0x00, 9, 8]),
    );
    pkg.raw_assets.insert(
        "Metadata/Properties.plist".to_string(),
        b"<?xml version=\"1.0\"?><plist/>".to_vec(),
    );
    pkg
}

#[test]
fn package_dir_atomic_roundtrips_real_native_bundle_and_overwrites_safely() {
    let root = temp_test_root("roundtrip");
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/samples/native_pages/native_dir_bundle.pages");
    let orig = PagesPackage::from_package_dir(&fixture).expect("open native_dir_bundle.pages");
    let dst = root.join("saved.pages");

    orig.save_package_dir_atomic(&dst)
        .expect("write new package dir");
    let reopened = PagesPackage::from_package_dir(&dst).expect("reopen saved package dir");
    assert_eq!(reopened.topology, ContainerTopology::PackageDirectory);
    assert_eq!(reopened.iwa_components.len(), orig.iwa_components.len());
    assert_eq!(reopened.raw_assets.len(), orig.raw_assets.len());
    for (k, v) in &orig.iwa_components {
        assert_eq!(
            reopened.iwa_components.get(k).map(|s| s.to_iwa_bytes()),
            Some(v.to_iwa_bytes()),
            "IWA mismatch for {k}"
        );
    }

    let mut updated = reopened;
    updated
        .raw_assets
        .insert("Data/extra.bin".to_string(), vec![0xAB; 64]);
    updated
        .save_package_dir_atomic(&dst)
        .expect("overwrite existing package dir");
    let reopened2 = PagesPackage::from_package_dir(&dst).expect("reopen overwritten package dir");
    assert_eq!(
        reopened2
            .raw_assets
            .get("Data/extra.bin")
            .map(Vec::as_slice),
        Some(&[0xABu8; 64][..])
    );

    let leftovers: Vec<_> = fs::read_dir(&root)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(leftovers, vec!["saved.pages".to_string()]);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn package_dir_atomic_rejects_traversal_depth_duplicates_and_non_dir_target() {
    let root = temp_test_root("guards");
    let dst = root.join("guarded.pages");

    let mut bad_traversal = minimal_package();
    bad_traversal
        .raw_assets
        .insert("../escape.bin".to_string(), vec![1, 2, 3]);
    assert!(matches!(
        bad_traversal.save_package_dir_atomic(&dst),
        Err(ContainerError::UnsafeEntryPath(_))
    ));
    assert!(!dst.exists());

    let mut bad_depth = minimal_package();
    let deep_name = format!("{}leaf.bin", "a/".repeat(MAX_DIR_WALK_DEPTH + 1));
    bad_depth.raw_assets.insert(deep_name, vec![1]);
    assert!(matches!(
        bad_depth.save_package_dir_atomic(&dst),
        Err(ContainerError::ZipLimitExceeded(_))
    ));
    assert!(!dst.exists());

    let mut bad_ci_dup = minimal_package();
    bad_ci_dup
        .raw_assets
        .insert("Data/Image.jpg".to_string(), vec![1]);
    bad_ci_dup
        .raw_assets
        .insert("data/image.jpg".to_string(), vec![2]);
    assert!(matches!(
        bad_ci_dup.save_package_dir_atomic(&dst),
        Err(ContainerError::ZipLimitExceeded(_))
    ));
    assert!(!dst.exists());

    let file_target = root.join("regular_file.pages");
    fs::write(&file_target, b"not a dir").unwrap();
    assert!(matches!(
        minimal_package().save_package_dir_atomic(&file_target),
        Err(ContainerError::IoError(_))
    ));
    assert_eq!(fs::read(&file_target).unwrap(), b"not a dir");

    let tight = SecurityBudget::strict_default().with_max_zip_entries(2);
    assert!(matches!(
        minimal_package().save_package_dir_atomic_with_budget(&dst, &tight),
        Err(ContainerError::Budget(_))
    ));
    assert!(!dst.exists());

    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn package_dir_atomic_rejects_symlink_destination() {
    use std::os::unix::fs::symlink;

    let root = temp_test_root("symlink");
    let real_dir = root.join("real.pages");
    fs::create_dir(&real_dir).unwrap();
    let link = root.join("link.pages");
    symlink(&real_dir, &link).unwrap();

    assert!(matches!(
        minimal_package().save_package_dir_atomic(&link),
        Err(ContainerError::UnsafeEntryPath(_))
    ));
    assert!(fs::symlink_metadata(&link)
        .unwrap()
        .file_type()
        .is_symlink());
    let _ = fs::remove_dir_all(&root);
}
