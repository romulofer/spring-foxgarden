use super::*;

fn java(source: &str) -> Tree {
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&tree_sitter_java::LANGUAGE.into()).expect("a bundled grammar must load");
    parser.parse(source, None).expect("parse")
}

#[test]
fn a_type_path_keeps_the_types_a_nested_one_sits_in() {
    for (written, path) in [
        ("Foo", "Foo"),
        ("int", "int"),
        ("Foo.Builder", "Foo.Builder"),
        ("com.example.Foo.Builder<String>", "Foo.Builder"),
        ("java.util.List<a.B.C>", "List"),
        ("Foo.Bar?", "Foo.Bar"),
    ] {
        assert_eq!(type_path(written), path, "{written}");
    }
}

#[test]
fn a_qualifier_is_the_types_before_a_name() {
    for (before, expected) in [
        ("return Foo.", Some("Foo")),
        ("(A.B.", Some("A.B")),
        ("com.example.Foo.", Some("Foo")),
        ("order.", None),
        ("Foo.order.", None),
        ("Foo().", None),
        ("Foo ", None),
        (".", None),
        ("", None),
        ("é.Éa.", Some("Éa")),
    ] {
        assert_eq!(qualifier(before, before.len()), expected, "{before:?}");
    }
}

/// Two types of one file may each have a `Builder`.
#[test]
fn a_path_finds_the_nested_type_of_that_type() {
    let source = "class A { class Builder {} }\nclass B { void run() { class Builder {} } }\n";
    let tree = java(source);
    let start = |name: &str| JAVA_TYPES.find(&tree, source, name).map(|node| node.start_byte());
    assert_eq!(start("Builder"), source.find("class Builder"));
    assert_eq!(start("A.Builder"), source.find("class Builder"));
    assert_eq!(start("B.Builder"), source.rfind("class Builder"));
    assert_eq!(start("C.Builder"), None);
    assert_eq!(start("A.B.Builder"), None);
}

#[test]
fn a_name_given_to_a_type_finds_that_type() {
    let source = "class A { class In { Object o = new Base(argument) { void on() {} }; } }\nenum E { X { void only() {} } }\n";
    let tree = java(source);
    let around = |needle: &str| {
        let byte = source.find(needle).unwrap();
        let node = tree.root_node().named_descendant_for_byte_range(byte, byte).unwrap();
        let found = JAVA_TYPES.around(node).unwrap();
        let name = JAVA_TYPES.name_of(found, source).unwrap();
        assert_eq!(JAVA_TYPES.find(&tree, source, &name), Some(found), "{name}");
        name
    };
    assert_eq!(around("Object o"), "A.In");
    assert_eq!(around("argument"), "A.In", "the object does not exist yet");
    assert_eq!(around("on()"), format!("object_creation_expression@{}", source.find("new Base").unwrap()));
    assert_eq!(around("only"), format!("enum_constant@{}", source.find("X {").unwrap()));
}
