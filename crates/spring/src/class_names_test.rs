use super::*;

fn names(of_jdk: &[&str], of_jars: &[&str]) -> ClassNames {
    let owned = |names: &[&str]| names.iter().map(|name| name.to_string()).collect();
    ClassNames::new(owned(of_jdk), owned(of_jars), Default::default())
}

#[test]
fn the_classes_that_start_with_a_word_come_best_first() {
    let names = names(
        &["java/awt/List", "java/util/List", "java/util/ListIterator", "sun/util/ListOfSuns", "java/util/Map"],
        &["org/lib/List", "org/lib/LISTING", "org/lib/Lis", "org/lib/lister/Other", "org/lib/List"],
    );
    let starting = |prefix: &str| names.fitting(prefix).into_iter().map(|(package, name, _)| format!("{package}{name}")).collect::<Vec<_>>();

    let lists = ["java/util/List", "org/lib/List"];
    assert_eq!(starting("List"), [&lists[..], &["java/awt/List", "java/util/ListIterator", "org/lib/LISTING"]].concat());
    assert_eq!(starting("LiSt")[..2], lists);
    assert!(names.fitting("List").iter().all(|(package, _, is_unlikely)| *is_unlikely == (*package == "java/awt/")));
    assert_eq!(starting("listi"), Vec::<String>::new(), "the first letter as it is");
    assert_eq!(starting("ListIterators"), Vec::<String>::new());
    assert_eq!(starting("M"), ["java/util/Map"]);
    assert_eq!(starting("Lí"), Vec::<String>::new());
    assert_eq!(starting("LI"), ["org/lib/LISTING", "org/lib/Lis", "java/util/List", "org/lib/List", "java/util/ListIterator", "java/awt/List"]);
    assert_eq!(starting("LisIt"), ["java/util/ListIterator"], "by the starts of its words");
}

#[test]
fn what_no_file_imports_is_left_out() {
    for class_name in ["java/util/Map$1", "java/util/Map$1Local", "org/lib/Order$Companion", "org/lib/package-info", "META-INF/versions/9/org/lib/A", "org/lib/ToolsKt", "InNoPackage", "org/lib/a"] {
        assert!(!is_offered(class_name), "{class_name}");
    }
    assert!(is_offered("org/lib/Order"));
    assert!(is_offered("java/util/Map$Entry"));
}

#[test]
fn a_class_declared_in_another_comes_after_the_others() {
    let names = names(&["java/util/Map$Entry", "java/util/Map"], &["org/lib/EntryPoint", "org/lib/Entry$Kind"]);
    assert_eq!(names.fitting("Ent"), [("org/lib/", "EntryPoint", false), ("java/util/Map$", "Entry", true)]);
    assert_eq!(names.fitting("Entry")[0], ("java/util/Map$", "Entry", true), "called just that");
    assert_eq!(names.fitting("Kin"), [("org/lib/Entry$", "Kind", true)]);

    let names = self::names(&["java/security/KeyStore$Entry", "java/util/Map$Entry", "javax/swing/RowFilter$Entry"], &[]);
    let around: Vec<_> = names.fitting("Entry").into_iter().map(|(around, ..)| around).collect();
    assert_eq!(around, ["java/util/Map$", "java/security/KeyStore$", "javax/swing/RowFilter$"], "the likeliest package first");
}
