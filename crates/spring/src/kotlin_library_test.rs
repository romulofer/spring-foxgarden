use super::*;
use crate::test_classes::{class, jar, kotlin_stdlib};

#[test]
fn the_standard_library_is_read_from_its_jar() {
    let dir = tempfile::tempdir().unwrap();
    let library = KotlinLibrary::open(&[dir.path().join("gone.jar"), kotlin_stdlib(dir.path())]).unwrap();

    assert_eq!(library.class("kotlin.collections.List").unwrap().supertypes, ["kotlin.collections.Collection<E>"]);
    assert!(library.class("kotlin.text.Regex").is_none());
    let of = |receiver: &str| {
        let extensions = library.extensions(receiver).iter();
        extensions.map(|extension| (extension.callable.name.as_str(), extension.is_deprecated)).collect::<Vec<_>>()
    };
    // One that source code can no longer call is left out, as are those of a
    // package that has to be imported.
    assert_eq!(of("kotlin.String"), [("trim", false), ("trim", false), ("toUpperCase", true)]);
    assert_eq!(of("kotlin.Any"), [("hash", false)]);
    assert_eq!(library.functions("listOf").len(), 2);
    assert!(library.functions("gone").is_empty() && library.functions("trim").is_empty());
    assert_eq!(of(""), [("let", false), ("to", false), ("atLeast", false), ("each", false), ("onEach", false)]);
}

#[test]
fn another_jar_is_not_the_standard_library() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("kotlin-stdlib-common-1.6.21.jar");
    jar(&path, &[("kotlin/Unit.class", &class("kotlin/Unit"))]);

    assert!(KotlinLibrary::open(&[path]).is_none());
    std::fs::rename(kotlin_stdlib(dir.path()), dir.path().join("other.jar")).unwrap();
    assert!(KotlinLibrary::open(&[dir.path().join("other.jar")]).is_none());
}
