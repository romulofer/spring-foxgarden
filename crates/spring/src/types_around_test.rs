use super::*;
use crate::{JAVA, KOTLIN};
use crate::type_names::{JAVA_TYPES, KOTLIN_TYPES, declared_name};

/// The types around the `|` in `marked`, one that `this` has no value of there
/// as `static Shop`.
fn told(language_id: &str, marked: &str) -> Vec<String> {
    let byte = marked.find('|').expect("a caret");
    let source = marked.replacen('|', "", 1);
    let (language, types) = match language_id {
        JAVA => (tree_sitter_java::LANGUAGE.into(), &JAVA_TYPES),
        _ => (crate::kotlin_grammar::LANGUAGE.into(), &KOTLIN_TYPES),
    };
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&language).expect("a bundled grammar must load");
    let tree = parser.parse(&source, None).expect("parse");
    let node = tree.root_node().named_descendant_for_byte_range(byte, byte).expect("a node");
    let written = |around: TypeAround| {
        let name = declared_name(around.type_node, &source).unwrap_or_else(|| around.type_node.kind().to_string());
        if around.has_value { name } else { format!("static {name}") }
    };
    types_around(language_id, types, node, &source).into_iter().map(written).collect()
}

#[test]
fn a_java_type_has_a_value_of_the_one_around_it_unless_it_is_static() {
    for (member, expected) in [
        ("class In { void run() { |a(); } }", &["In", "Shop"][..]),
        ("@Nested class In { void run() { |a(); } }", &["In", "Shop"]),
        ("class In { static void run() { |a(); } }", &["static In", "static Shop"]),
        ("static class In { void run() { |a(); } }", &["In", "static Shop"]),
        ("static class In { class Deep { void run() { |a(); } } }", &["Deep", "In", "static Shop"]),
        ("class In { static class Deep { void run() { |a(); } } }", &["Deep", "static In", "static Shop"]),
        ("enum In { ONE; void run() { |a(); } }", &["In", "static Shop"]),
        ("record In(int size) { void run() { |a(); } }", &["In", "static Shop"]),
        ("interface In { default void run() { |a(); } }", &["In", "static Shop"]),
        ("interface In { int SIZE = |a(); }", &["static In", "static Shop"]),
        ("interface In { class Deep { void run() { |a(); } } }", &["Deep", "static In", "static Shop"]),
        ("void run() { class In { void run() { |a(); } } }", &["In", "Shop"]),
        ("static void run() { class In { void run() { |a(); } } }", &["In", "static Shop"]),
        ("void run() { each(new Task() { void run() { |a(); } }); }", &["object_creation_expression", "Shop"]),
        ("static { each(new Task() { void run() { |a(); } }); }", &["object_creation_expression", "static Shop"]),
    ] {
        assert_eq!(told(JAVA, &format!("class Shop {{\n    {member}\n}}\n")), expected, "{member}");
    }
}

#[test]
fn a_kotlin_type_has_a_value_of_the_one_around_it_when_it_is_inner() {
    for (member, expected) in [
        ("class In { fun run() { |a() } }", &["In", "static Shop"][..]),
        ("inner class In { fun run() { |a() } }", &["In", "Shop"]),
        ("@Nested\n    inner class In { fun run() { |a() } }", &["In", "Shop"]),
        ("object In { fun run() { |a() } }", &["In", "static Shop"]),
        ("companion object { fun run() { |a() } }", &["companion_object", "static Shop"]),
        ("interface In { fun run() { |a() } }", &["In", "static Shop"]),
        ("fun run() { class In { fun run() { |a() } } }", &["In", "Shop"]),
        ("val task = object : Task { fun run() { |a() } }", &["object_literal", "Shop"]),
    ] {
        assert_eq!(told(KOTLIN, &format!("class Shop {{\n    {member}\n}}\n")), expected, "{member}");
    }
}
