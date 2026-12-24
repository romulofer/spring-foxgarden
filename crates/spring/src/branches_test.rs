use super::*;
use tree_sitter::{Language, Parser, Tree};

fn parse(language: Language, source: &str) -> Tree {
    let mut parser = Parser::new();
    parser.set_language(&language).unwrap();
    parser.parse(source, None).unwrap()
}

fn first<'a>(tree: &'a Tree, kinds: &[&str]) -> Node<'a> {
    let mut found = None;
    walk_tree(tree.root_node(), |node, _| {
        if kinds.contains(&node.kind()) {
            found = Some(node);
            return Walk::Stop;
        }
        Walk::Descend
    });
    found.expect("the source has one")
}

fn written(nodes: Vec<Node>, source: &str) -> Vec<String> {
    nodes.into_iter().map(|node| source[node.byte_range()].to_string()).collect()
}

const BRANCHING: &[&str] = &["ternary_expression", "if_expression", "when_expression", "try_expression", "switch_expression"];

#[test]
fn each_branch_that_gives_a_value_is_told() {
    let kotlin = |body: &str| {
        let source = format!("fun a() = {body}");
        let tree = parse(crate::kotlin_grammar::LANGUAGE.into(), &source);
        values_of_branches(first(&tree, BRANCHING), &source).map(|values| written(values, &source))
    };
    for (body, expected) in [
        ("if (b) c else d", &["c", "d"][..]),
        ("if (b) { c(); d } else null", &["d"]),
        ("when (b) { is C -> d; E, F -> { g; h }; else -> throw i }", &["d", "h"]),
        ("when { b -> c else -> return d }", &["c"]),
        ("try { b; c } catch (e: E) { d } finally { f }", &["c", "d"]),
    ] {
        assert_eq!(kotlin(body).unwrap(), expected, "{body}");
    }
    assert_eq!(kotlin("run { if (b) c }"), None);

    let java = |body: &str| {
        let source = format!("class A {{ Object a() {{ return {body}; }} }}");
        let tree = parse(tree_sitter_java::LANGUAGE.into(), &source);
        written(values_of_branches(first(&tree, BRANCHING), &source).unwrap(), &source)
    };
    assert_eq!(java("b ? c : null"), ["c"]);
    assert_eq!(java("switch (b) { case C -> d; case E -> { f(() -> { return g; }); yield h; } default -> throw i(); }"), ["d", "h"]);
    assert_eq!(java("switch (b) { case C: yield d; default: yield e; }"), ["d", "e"]);
}

#[test]
fn a_lambda_returns_what_is_its_own() {
    let returned = |language: Language, source: &str| {
        let tree = parse(language, source);
        written(returned_values(first(&tree, &["lambda_expression", "lambda_literal"]), source), source)
    };
    let kotlin = |lambda: &str| returned(crate::kotlin_grammar::LANGUAGE.into(), &format!("val a = b.map {lambda}"));
    assert_eq!(kotlin("{ c }"), ["c"]);
    assert_eq!(kotlin("{ if (c) return@map d; e }"), ["d", "e"]);
    assert_eq!(kotlin("{ return@map d }"), ["d"]);
    assert_eq!(kotlin("{ c -> c.each { return@each d }; return e }"), [""; 0]);

    let java = |lambda: &str| returned(tree_sitter_java::LANGUAGE.into(), &format!("class A {{ B a = b.map({lambda}); }}"));
    assert_eq!(java("c -> d"), ["d"]);
    assert_eq!(java("c -> { if (c) { return d; } e(f -> { return f; }); return null; }"), ["d"]);
}
