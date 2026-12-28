use super::*;
use crate::test_classes::{class, jar, kotlin_stdlib, kotlin_file, kotlin_module};

fn open(jars: &[PathBuf]) -> Option<KotlinLibrary> {
    KotlinLibrary::open(jars, &JarIndex::of_jars(jars.to_vec()))
}

#[test]
fn the_standard_library_is_read_from_its_jar() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(&[dir.path().join("gone.jar"), kotlin_stdlib(dir.path())]).unwrap();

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

    assert!(open(&[path]).is_none());
    std::fs::rename(kotlin_stdlib(dir.path()), dir.path().join("other.jar")).unwrap();
    assert!(open(&[dir.path().join("other.jar")]).is_none());
}

#[test]
fn other_names_for_types_are_known() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.jar");
    let entries = [
        ("kotlin/test/AnnotationsKt.class", kotlin_file("kotlin/test/AnnotationsKt", "typealias Test\ntypealias Ignore", &[])),
        ("META-INF/test.kotlin_module", kotlin_module(&["kotlin/test/AnnotationsKt"])),
    ];
    jar(&path, &entries.each_ref().map(|(name, content)| (*name, &content[..])));
    let library = open(&[kotlin_stdlib(dir.path()), path]).unwrap();
    assert!(library.is_alias("kotlin.test.Test") && library.is_alias("kotlin.test.Ignore"));
    assert!(!library.is_alias("Test") && !library.is_alias("kotlin.test.AnnotationsKt"));
    assert_eq!(library.fitting("Tes").0, ["kotlin.test.Test"]);
}

#[test]
fn what_can_be_imported_is_known_though_no_list_has_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ui.jar");
    let entries = [
        ("shop/ui/LocalsKt.class", kotlin_file("shop/ui/LocalsKt", "val LocalOrder: kotlin.Int\nfun kotlin.Int.pad(): kotlin.Int", &[])),
        ("META-INF/ui.kotlin_module", kotlin_module(&["shop/ui/LocalsKt"])),
    ];
    jar(&path, &entries.each_ref().map(|(name, content)| (*name, &content[..])));
    let library = open(&[kotlin_stdlib(dir.path()), path]).unwrap();
    assert!(library.has_function("shop.ui", "LocalOrder") && library.has_function("shop.ui", "pad"));
    // Deprecated.
    assert!(library.has_function("kotlin.text", "toUpperCase"));
    assert!(!library.has_function("shop", "LocalOrder") && !library.has_function("shop.ui", "Local"));
}

#[test]
fn what_a_word_may_start_is_found_by_its_first_letters() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(&[kotlin_stdlib(dir.path())]).unwrap();
    let starting = |prefix: &str| {
        let (types, functions) = library.fitting(prefix);
        let functions = functions.into_iter().map(|functions| functions[0].callable.name.as_str());
        types.into_iter().chain(functions).collect::<Vec<_>>()
    };

    assert!(starting("Li").contains(&"kotlin.collections.List"));
    assert_eq!(starting("LISTO"), Vec::<&str>::new());
    assert_eq!(starting("lISTO"), ["listOf"]);
    assert_eq!(starting("lO"), ["listOf"]);
    // Neither one that extends a type nor a letter of more than one byte.
    assert_eq!(starting("trim"), Vec::<&str>::new());
    assert_eq!(starting("lí"), Vec::<&str>::new());
}
