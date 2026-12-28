use snekbox_nasani::{
    clean_unused_uploads, compare_validation_reports, parse_photo_kinds, repair_namespace_string,
};
use serde_json::json;
use std::fs;

#[test]
fn nas01_namespace_photo_kinds_upload_lock_and_compare_safety() {
    assert_eq!(
        repair_namespace_string("NASANICOREModelsNewsModel"),
        r"\NASANICORE\Models\NewsModel"
    );
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir_all(tmp.path().join("config")).unwrap();
    fs::write(
        tmp.path().join("config/type-photo.php"),
        "<?php return ['banner' => ['kind' => 'static'], 'gallery' => ['kind' => 'album']];",
    )
    .unwrap();
    let kinds = parse_photo_kinds(tmp.path());
    assert_eq!(kinds.get("gallery").map(|s| s.as_str()), Some("album"));
    assert!(clean_unused_uploads(tmp.path(), &["x.jpg".into()], true, "locked").is_err());

    let base = json!({ "scanId": "s1", "score": 80, "issues": [{ "id": "slug_act_1" }] });
    let target = json!({
        "scanId": "s2",
        "score": 90,
        "issues": [],
        "dbCoverage": { "complete": false }
    });
    let diff = compare_validation_reports(&base, &target);
    assert!(diff["resolved"].as_array().unwrap().is_empty());
}
