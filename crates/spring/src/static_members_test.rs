use super::*;

/// The names of the fields and methods `type_name` has by itself.
fn members(source: &str, type_name: &str) -> Vec<String> {
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&tree_sitter_java::LANGUAGE.into()).expect("a bundled grammar must load");
    let tree = parser.parse(source, None).expect("parse");
    let (fields, methods) = static_members(&tree, source, type_name, false);
    fields.into_iter().map(|f| f.name).chain(methods.into_iter().map(|m| m.name)).collect()
}

#[test]
fn a_class_has_its_static_members_without_a_value() {
    let source = "class Foo {\n    static final int A = 1, B = 2;\n    private static int hidden;\n    int own;\n    static Foo of(int x) { return null; }\n    private static void helper() {}\n    void run() {}\n    static class Nested { static int deep; }\n}\n";
    assert_eq!(members(source, "Foo"), ["A", "B", "of"]);
    assert_eq!(members(source, "Nested"), ["deep"]);
    assert!(members(source, "Other").is_empty());
}

#[test]
fn an_enum_has_its_constants() {
    let source = "enum Color {\n    RED, GREEN(1) { void x() {} };\n    static int count;\n    int own;\n    static Color any() { return RED; }\n}\n";
    assert_eq!(members(source, "Color"), ["RED", "GREEN", "count", "any", "values", "valueOf"]);
}

#[test]
fn interfaces_and_records_have_static_members_too() {
    assert_eq!(members("interface I { int K = 1; void run(); static I of() { return null; } }", "I"), ["K", "of"]);
    assert_eq!(members("record R(int q) { static int z; static R of() { return null; } }", "R"), ["z", "of"]);
}

#[test]
fn the_types_declared_in_a_type_are_listed_with_their_keyword() {
    let source = "class Foo {\n    static class Builder {}\n    interface Listener { enum Kind { A } }\n    record Id(int v) {}\n    private class Hidden {}\n    void run() { class Local {} }\n}\nenum Color { RED; enum Shade { DARK } }\n";
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&tree_sitter_java::LANGUAGE.into()).expect("a bundled grammar must load");
    let tree = parser.parse(source, None).expect("parse");
    let nested = |name: &str| nested_types(&tree, source, name, false).into_iter().map(|(name, keyword)| format!("{keyword} {name}")).collect::<Vec<_>>();
    assert_eq!(nested("Foo"), ["class Builder", "interface Listener", "record Id"]);
    assert_eq!(nested("Foo.Listener"), ["enum Kind"]);
    assert_eq!(nested("Color"), ["enum Shade"]);
    assert!(nested("Other").is_empty());
}

/// What a type hands down of what it has without a value.
#[test]
fn a_subtype_has_the_static_members_of_a_class_and_the_constants_of_an_interface() {
    use crate::code_model::type_members;
    use crate::{JAVA, KOTLIN};
    use fg_extension::MemberView;

    let handed_down = |language_id: &str, language: tree_sitter::Language, source: &str, name: &str| {
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&language).expect("a bundled grammar must load");
        let tree = parser.parse(source, None).expect("parse");
        let told = |view| type_members(language_id, &tree, source, name, view).into_iter().map(|member| member.name).collect::<Vec<_>>().join(" ");
        (told(MemberView::StaticWithInherited), told(MemberView::InheritedStatic))
    };
    let java = "class Base {\n    static int MAX;\n    private static int HIDDEN;\n    int own;\n    static void open() { }\n    enum Kind { A }\n}\ninterface Limits {\n    int LOW = 1;\n    static void check() { }\n}\n";
    let of_java = |name| handed_down(JAVA, tree_sitter_java::LANGUAGE.into(), java, name);
    assert_eq!(of_java("Base"), ("MAX open Kind".to_string(), "MAX open Kind".to_string()));
    assert_eq!(of_java("Limits"), ("LOW check".to_string(), "LOW".to_string()));
    let kotlin = "open class Base {\n    val own = 1\n    companion object {\n        const val MAX = 1\n        private val hidden = 1\n        fun open() { }\n    }\n    class Part\n}\ninterface Limits {\n    companion object { val LOW = 1 }\n}\n";
    let of_kotlin = |name| handed_down(KOTLIN, crate::kotlin_grammar::LANGUAGE.into(), kotlin, name);
    assert_eq!(of_kotlin("Base"), ("MAX open Part".to_string(), "MAX open Part".to_string()));
    assert_eq!(of_kotlin("Limits"), ("LOW".to_string(), String::new()));
}
