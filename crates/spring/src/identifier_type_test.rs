use super::*;
use crate::type_names::type_path;

use tree_sitter::Tree;

/// The type the declaration of `name` tells by itself.
fn type_of_identifier_java(tree: &Tree, source: &str, byte: usize, name: &str) -> Option<String> {
    match declared_java(tree, source, byte, name)? {
        Declared::Type(written) => Some(type_path(&written)),
        Declared::Value(..) | Declared::OfFunction(..) | Declared::Collected(..) | Declared::Unknown => None,
    }
}

/// The type the declaration of `name` tells by itself.
fn type_of_identifier_kotlin(tree: &Tree, source: &str, byte: usize, name: &str) -> Option<String> {
    match declared_kotlin(tree, source, byte, name)?.0 {
        Declared::Type(written) => Some(type_path(&written)),
        Declared::Value(..) | Declared::OfFunction(..) | Declared::Collected(..) | Declared::Unknown => None,
    }
}

/// Parses with this extension's own grammar — in real use the editor does
/// the parsing, so what these tests need is any tree of the right grammar.
fn parser(language: tree_sitter::Language) -> tree_sitter::Parser {
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&language).expect("a bundled grammar must load");
    parser
}

fn parsed(source: &str) -> Tree {
    let mut parser = parser(tree_sitter_java::LANGUAGE.into());
    parser.parse(source, None).expect("parse")
}

#[test]
fn resolves_a_parameter_type() {
    let source = "class Foo {\n    void run(Bar param) {\n        int x = 0;\n    }\n}\n";
    let tree = parsed(source);
    let cursor = source.find("int x").unwrap();
    assert_eq!(
        type_of_identifier_java(&tree, source, cursor, "param"),
        Some("Bar".to_string())
    );
}

#[test]
fn resolves_a_local_variables_type() {
    let source = "class Foo {\n    void run() {\n        Bar local = new Bar();\n        int x = 0;\n    }\n}\n";
    let tree = parsed(source);
    let cursor = source.find("int x").unwrap();
    assert_eq!(
        type_of_identifier_java(&tree, source, cursor, "local"),
        Some("Bar".to_string())
    );
}

#[test]
fn resolves_a_field_type_when_nothing_shadows_it() {
    let source = "class Foo {\n    private Bar field;\n    void run() {\n        int x = 0;\n    }\n}\n";
    let tree = parsed(source);
    let cursor = source.find("int x").unwrap();
    assert_eq!(
        type_of_identifier_java(&tree, source, cursor, "field"),
        Some("Bar".to_string())
    );
}

#[test]
fn a_local_shadowing_a_field_resolves_to_the_local() {
    let source = "class Foo {\n    private Bar shared;\n    void run() {\n        Baz shared = new Baz();\n        int x = 0;\n    }\n}\n";
    let tree = parsed(source);
    let cursor = source.find("int x").unwrap();
    assert_eq!(
        type_of_identifier_java(&tree, source, cursor, "shared"),
        Some("Baz".to_string())
    );
}

#[test]
fn an_undeclared_name_returns_none() {
    let source = "class Foo {\n    void run() {\n        int x = 0;\n    }\n}\n";
    let tree = parsed(source);
    let cursor = source.find("int x").unwrap();
    assert_eq!(type_of_identifier_java(&tree, source, cursor, "neverDeclared"), None);
}

#[test]
fn a_jdk_typed_local_resolves_syntactically_like_any_other_type() {
    // No classpath awareness at this layer — filtering JDK types out
    // is the member lookup's job (the resolved name fails to find a
    // matching project source file), not this function's.
    let source = "class Foo {\n    void run() {\n        String s = \"hi\";\n        int x = 0;\n    }\n}\n";
    let tree = parsed(source);
    let cursor = source.find("int x").unwrap();
    assert_eq!(
        type_of_identifier_java(&tree, source, cursor, "s"),
        Some("String".to_string())
    );
}

#[test]
fn strips_generics_and_package_qualification_same_as_superclass_name() {
    let source = "class Foo {\n    void run(java.util.List<String> items) {\n        int x = 0;\n    }\n}\n";
    let tree = parsed(source);
    let cursor = source.find("int x").unwrap();
    assert_eq!(
        type_of_identifier_java(&tree, source, cursor, "items"),
        Some("List".to_string())
    );
}

#[test]
fn returns_none_outside_any_class() {
    let source = "// just a comment\n";
    let tree = parsed(source);
    assert_eq!(type_of_identifier_java(&tree, source, 0, "x"), None);
}

/// A local `val` shadows a constructor property of the same name.
#[test]
fn kotlin_local_val_shadows_a_constructor_property() {
    let source = "class A(val repo: Repo) {\n    fun f() {\n        val repo = Other()\n        repo.\n    }\n}\n";
    let mut parser = parser(crate::kotlin_grammar::LANGUAGE.into());
    let tree = parser.parse(source, None).expect("parse");
    let cursor = source.find("repo.").unwrap();
    assert_eq!(type_of_identifier_kotlin(&tree, source, cursor, "repo").as_deref(), Some("Other"));
}

/// A local declared after the cursor is not in scope there, so the field wins.
#[test]
fn a_local_declared_after_the_cursor_is_not_yet_in_scope() {
    let source = "class Foo {\n    private Bar shared;\n    void run() {\n        int x = 0;\n        Baz shared = new Baz();\n    }\n}\n";
    let tree = parsed(source);
    let cursor = source.find("int x").unwrap();
    assert_eq!(
        type_of_identifier_java(&tree, source, cursor, "shared"),
        Some("Bar".to_string())
    );
}

/// Of two same-named locals, the nearest one before the cursor wins.
#[test]
fn the_nearest_preceding_local_of_a_name_wins() {
    let source = "class Foo {\n    void run() {\n        Bar a = null;\n        a.f();\n        Baz a = null;\n        a.g();\n    }\n}\n";
    let tree = parsed(source);
    let first = source.find("a.f").unwrap();
    let second = source.find("a.g").unwrap();
    assert_eq!(type_of_identifier_java(&tree, source, first, "a"), Some("Bar".to_string()));
    assert_eq!(type_of_identifier_java(&tree, source, second, "a"), Some("Baz".to_string()));
}
