use super::*;
use crate::test_classes::jar;

#[test]
fn a_class_is_read_from_the_first_jar_that_has_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| dir.path().join(name);
    jar(&path("a.jar"), &[("shop/Order.class", b"order"), ("shop/Shop$Till.class", b"till, compressed"), ("shop/Order.txt", b"text")]);
    jar(&path("b.jar"), &[("shop/Order.class", b"another"), ("shop/Line.class", b"line")]);
    std::fs::write(path("c.jar"), b"no jar at all").unwrap();
    let index = JarIndex::of_jars(["c.jar", "a.jar", "none.jar", "b.jar", "a.jar"].map(path));

    let class = |name: &str| index.class(name).map(|bytes| String::from_utf8(bytes).unwrap());
    assert_eq!(class("shop/Order").as_deref(), Some("order"));
    assert_eq!(class("shop/Shop$Till").as_deref(), Some("till, compressed"));
    assert_eq!(class("shop/Line").as_deref(), Some("line"));
    assert_eq!(class("shop/Order.txt"), None);
    assert_eq!(class("shop/None"), None);
}

#[test]
fn the_kotlin_modules_of_every_jar_are_found() {
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| dir.path().join(name);
    jar(&path("a.jar"), &[("META-INF/a.kotlin_module", b"of a"), ("META-INF/MANIFEST.MF", b"none"), ("shop/A.class", b"class")]);
    jar(&path("b.jar"), &[("shop/b.kotlin_module", b"misplaced"), ("META-INF/b.kotlin_module", b"of b")]);
    let mut index = JarIndex::of_jars(["a.jar", "b.jar"].map(path));

    assert_eq!(index.kotlin_modules().collect::<Vec<_>>(), [b"of a", b"of b"]);
    assert_eq!(index.take_names(), ["shop/A"]);
}

/// The layout before JDK 12 has no modules, and `-modules` folders have none.
#[test]
fn an_older_release_has_the_classes_that_name_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ct.sym");
    jar(
        &path,
        &[
            ("8/java/util/List.sig", b"8"),
            ("9A/java.base/java/util/List.sig", b"9 and 10"),
            ("BCDEFG/java.base/java/util/List.sig", b"11 to 16"),
            ("G-modules/java.base/module-info.sig", b"none"),
        ],
    );
    let list = |release| JarIndex::of_older_release(path.clone(), release).class("java/util/List");

    assert_eq!(list(8).as_deref(), Some(&b"8"[..]));
    assert_eq!(list(10).as_deref(), Some(&b"9 and 10"[..]));
    assert_eq!(list(16).as_deref(), Some(&b"11 to 16"[..]));
    assert_eq!(list(17), None);
    assert_eq!(list(99), None);
}
