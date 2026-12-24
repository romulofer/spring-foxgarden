use fg_extension::MemberView;

use super::*;
use crate::told_this_test::with_this_told;
use crate::{JAVA, KOTLIN};

fn parse(language_id: &str, source: &str) -> Tree {
    let language = if language_id == JAVA { tree_sitter_java::LANGUAGE.into() } else { crate::kotlin_grammar::LANGUAGE.into() };
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&language).expect("a bundled grammar must load");
    parser.parse(source, None).expect("parse")
}

/// What the word after the `|` in `marked` may be a member of: `Order`, with
/// the members to follow, `static Shop` where there is no value of it. What it
/// has without one comes after each type and is left out here.
fn told(language_id: &str, marked: &str) -> Vec<String> {
    let byte = marked.find('|').expect("a caret");
    let source = marked.replacen('|', "", 1);
    let tree = parse(language_id, &source);
    let receivers = implicit_receivers(language_id, &tree, &source, byte);
    let receivers = receivers.into_iter().flat_map(|receiver| with_this_told(language_id, &tree, &source, receiver));
    let written = |receiver: ReceiverType| {
        let steps: String = receiver.steps.iter().map(|step| format!(".{}", step.name)).collect();
        let view = if receiver.view == MemberView::StaticInside { "static " } else { "" };
        format!("{view}{}{steps}", receiver.type_name)
    };
    let mut told: Vec<String> = receivers.map(written).collect();
    for at in (1..told.len()).rev() {
        if told[at] == format!("static {}", told[at - 1]) {
            told.remove(at);
        }
    }
    told
}

fn java(member: &str) -> Vec<String> {
    told(JAVA, &format!("import shop.Order;\nclass Shop extends Base {{\n    class Inner {{ }}\n    {member}\n}}\n"))
}

fn kotlin(member: &str) -> Vec<String> {
    told(KOTLIN, &format!("import shop.Order\n\nclass Shop(val orders: Orders) : Base(1) {{\n    {member}\n}}\n"))
}

const NONE: [&str; 0] = [];

#[test]
fn a_java_word_is_a_member_of_the_type_around() {
    for member in [
        "void run() { |fi }",
        "void run() {\n        |fi\n    }",
        "void run() { return |fi; }",
        "void run() { orders.add(|fi); }",
        "void run() { orders.each(it -> |fi); }",
        "void run() { if (|fi) { } }",
        "void run() { boolean is = 1 <|fi; }",
        "Shop() { |fi }",
        "Order order = |fi;",
    ] {
        assert_eq!(java(member), ["Shop"], "{member}");
    }
    assert_eq!(java("Task task = new Task() { void run() { |fi } };"), ["object_creation_expression@81", "Shop"]);
    assert_eq!(java("static Task task = new Task() { void run() { |fi } };"), ["object_creation_expression@88", "static Shop"]);
    assert_eq!(java("class Till { void run() { |fi } }"), ["Shop.Till", "Shop"]);
    assert_eq!(java("static class Till { void run() { |fi } }"), ["Shop.Till", "static Shop"]);
    for member in ["static void run() { |fi }", "static Order order = |fi;", "static { |fi }"] {
        assert_eq!(java(member), ["static Shop"], "{member}");
    }
}

#[test]
fn a_java_word_that_is_no_value_is_a_member_of_nothing() {
    for member in [
        "|fi",
        "private |fi",
        "return |fi",
        "@|fi void run() { }",
        "void run(|fi order) { }",
        "void run() throws |fi { }",
        "void run() { new |fi(); }",
        "void run() { Order |fi = null; }",
        "void run() { order.|fi; }",
        "void run() { List<|fi> all; }",
        "void run() { @|fi Order order; }",
        "void run() { String name = \"|fi\"; }",
        "void run() { // |fi\n }",
    ] {
        assert_eq!(java(member), NONE, "{member}");
    }
}

#[test]
fn a_kotlin_word_is_a_member_of_every_this_around() {
    for (member, expected) in [
        ("fun run() { |fi }", &["Shop"][..]),
        ("fun run() = |fi", &["Shop"]),
        ("val order = |fi", &["Shop"]),
        ("val order get() = |fi", &["Shop"]),
        ("init { |fi }", &["Shop"]),
        ("fun Order.run() { |fi }", &["Order", "Shop"]),
        ("fun run(order: Order) { order.apply { |fi } }", &["Order", "Shop"]),
        ("fun run(order: Order) { order.apply {\n        |fi\n    } }", &["Order", "Shop"]),
        ("fun run(order: Order) { order.also { |fi } }", &["Shop"]),
        ("fun Order.run(name: String) { name.apply { |fi } }", &["String", "Order", "Shop"]),
        ("companion object { fun run() { |fi } }", &["companion_object@66", "static Shop"]),
        ("val task = object : Task { fun run() { |fi } }", &["object_literal@77", "Shop"]),
        ("inner class Till { fun run() { |fi } }", &["Shop.Till", "Shop"]),
        ("fun run(order: Order) { order.apply { each(object : Task { fun run() { |fi } }) } }", &["object_literal@109", "Order", "Shop"]),
        ("fun run(order: Order) { order.edit { |fi } }", &["Order.edit", "Shop"]),
    ] {
        assert_eq!(kotlin(member), expected, "{member}");
    }
    assert_eq!(told(KOTLIN, "fun Order.run() {\n    |fi\n}\n"), ["Order"]);
    assert_eq!(told(KOTLIN, "fun Order.run() = object : Task {\n    fun run() { |fi }\n}\n"), ["object_literal@18", "Order"]);
    assert_eq!(told(KOTLIN, "fun run() {\n    |fi\n}\n"), NONE);
}

#[test]
fn a_kotlin_word_that_is_no_value_is_a_member_of_nothing() {
    for member in [
        "|fi",
        "override |fi",
        "val |fi = 1",
        "val order: |fi = 1",
        "fun run(|fi: Order) { }",
        "fun run(order: |fi) { }",
        "fun |fi() { }",
        "@|fi fun run() { }",
        "fun run() { order.|fi }",
        "fun run() { order as |fi }",
        "fun run() { \"|fi\" }",
    ] {
        assert_eq!(kotlin(member), NONE, "{member}");
    }
}
