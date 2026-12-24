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

/// What `jlink --compress` leaves out: strings shared by all classes.
#[test]
fn shared_strings_are_put_back() {
    let string = |at: u64| ["Code", "(L;I)V", "java/util", "Map"].get(at as usize).map(|text| text.as_bytes().to_vec());
    let start = |count: u8| [&[0xCA, 0xFE, 0xBA, 0xBE, 0, 0, 0, 65, 0][..], &[count]].concat();
    let utf8 = |text: &str| [&[1, 0, text.len() as u8][..], text.as_bytes()].concat();
    let long = [&[5][..], &[9; 8]].concat();
    // Numbers of 1, 2 and 4 bytes.
    let shared = [&[23, 0x20 | 0x80][..], &[25, 0x40 | 0x80, 1, 0x25 | 0x80, 0x22 | 0x80, 0, 0, 0, 3], &[25, 0x21 | 0x80, 0x20 | 0x80]].concat();
    let content = [start(8), utf8("own"), long.clone(), shared, vec![7, 0, 1], vec![3, 3, 3]].concat();
    let whole = [start(8), utf8("own"), long, utf8("Code"), utf8("(Ljava/util/Map;I)V"), utf8("(L;I)V"), vec![7, 0, 1], vec![3, 3, 3]].concat();
    assert_eq!(with_strings(&content, string).unwrap(), whole);
    for length in 0..content.len() - 3 {
        assert_eq!(with_strings(&content[..length], string), None, "{length} bytes");
    }
    // Two are left out, and one is given.
    assert_eq!(with_strings(&content, |at| if at == 1 { Some(b"(L;L;)V".to_vec()) } else { string(at) }), None);
}

/// `FOXGARDEN_IMAGES` has pairs of images joined by `:`, one not compressed and
/// one that `jlink --compress` made of the same modules.
#[test]
#[ignore = "needs images made with jlink"]
fn a_real_image_reads_the_same_compressed() {
    let images = std::env::var("FOXGARDEN_IMAGES").expect("FOXGARDEN_IMAGES");
    let paths: Vec<&str> = images.split(':').collect();
    for pair in paths.chunks(2) {
        let [plain, compressed] = [pair[0], pair[1]].map(|path| JImage::open(Path::new(path)).unwrap());
        let names = plain.names();
        assert!(names.len() > 1000 && names.len() == compressed.names().len());
        for name in names {
            let of = |image: &JImage, path: &str| {
                let bytes = image.class(&name).unwrap_or_else(|| panic!("{name} is not read from {path}"));
                crate::class_file::parse(&bytes).unwrap_or_else(|| panic!("{name} of {path} is no class file"))
            };
            assert_eq!(of(&plain, pair[0]), of(&compressed, pair[1]), "{name}");
        }
    }
}
