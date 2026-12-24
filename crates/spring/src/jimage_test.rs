use super::*;
use crate::test_classes::jimage;

fn image(classes: &[(&str, Vec<u8>)]) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("modules");
    std::fs::write(&path, jimage(classes)).unwrap();
    (dir, path)
}

/// Enough of them that some share a place in the index.
#[test]
fn every_class_is_found_by_its_name_in_whatever_module_has_it() {
    let names: Vec<String> = (0..60).map(|at| format!("java/{}/Type{at}$In", ["util", "lang", "io"][at % 3])).collect();
    let classes: Vec<(&str, Vec<u8>)> = names.iter().map(|name| (name.as_str(), name.as_bytes().to_vec())).collect();
    let (_dir, path) = image(&classes);
    let image = JImage::open(&path).unwrap();

    for name in &names {
        assert_eq!(image.class(name).as_deref(), Some(name.as_bytes()), "{name}");
    }
    for other in ["java/util/Type1", "java/util/Type1$In", "java/none/Type0$In", "Type0$In", ""] {
        assert_eq!(image.class(other), None, "{other}");
    }
    let mut found = image.names();
    found.sort_unstable();
    let mut expected = names.clone();
    expected.sort_unstable();
    assert_eq!(found, expected);
}

#[test]
fn another_file_or_one_cut_short_has_no_class() {
    let (_dir, path) = image(&[("java/util/List", vec![7; 40])]);
    assert_eq!(JImage::open(&path).unwrap().names(), ["java/util/List"]);
    let whole = std::fs::read(&path).unwrap();
    for length in 0..whole.len() {
        std::fs::write(&path, &whole[..length]).unwrap();
        let found = JImage::open(&path).and_then(|image| image.class("java/util/List"));
        // What is missing at the end may be another file's.
        assert!(found.is_none_or(|found| found == [7; 40]), "{length} bytes");
    }
    std::fs::write(&path, [b'x'; 400]).unwrap();
    assert!(JImage::open(&path).is_none());
}
