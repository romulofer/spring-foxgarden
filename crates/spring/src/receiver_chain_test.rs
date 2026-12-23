use super::*;

fn parse(language: tree_sitter::Language, source: &str) -> Tree {
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&language).expect("a bundled grammar must load");
    parser.parse(source, None).expect("parse")
}

/// The chain before the `.` of `.HERE`, written `name` or `name/arguments`.
fn chain(language: tree_sitter::Language, source: &str) -> Option<String> {
    let tree = parse(language, source);
    let links = chain_before(&tree, source, source.find(".HERE").unwrap())?;
    let written = links.iter().map(|link| match link.arguments {
        Some(count) => format!("{}/{count}", link.name),
        None => link.name.to_string(),
    });
    Some(written.collect::<Vec<_>>().join(" "))
}

fn java(expression: &str) -> Option<String> {
    chain(tree_sitter_java::LANGUAGE.into(), &format!("class A {{\n    void run() {{\n        {expression}\n    }}\n}}\n"))
}

fn kotlin(expression: &str) -> Option<String> {
    chain(tree_sitter_kotlin_ng::LANGUAGE.into(), &format!("fun run() {{\n    {expression}\n}}\n"))
}

#[test]
fn a_chain_is_read_back_to_its_first_link() {
    for (expression, expected) in [
        ("foo.HERE;", "foo"),
        ("return foo.bar.HERE;", "foo bar"),
        ("use(foo.bar().HERE);", "foo bar/0"),
        ("this.foo.get(1, bar(2, 3)).HERE;", "this foo get/2"),
        ("foo.get(new int[] {1, 2}).HERE;", "foo get/1"),
        ("foo.get( ).HERE;", "foo get/0"),
        ("new Box<Foo, List<Bar>>(1).HERE;", "Box/1"),
        ("((Foo) bar).baz.HERE;", "/1 baz"),
        ("return (foo).HERE;", "/1"),
        ("a = b + foo.HERE;", "foo"),
        ("é.ção.HERE;", "é ção"),
    ] {
        assert_eq!(java(expression).as_deref(), Some(expected), "{expression}");
    }
}

#[test]
fn a_chain_goes_on_over_lines_and_comments() {
    assert_eq!(java("foo\n            .bar() // one, two)\n            .baz(1)\n            .HERE;").as_deref(), Some("foo bar/0 baz/1"));
    assert_eq!(java("foo /* a.b */ .bar.HERE;").as_deref(), Some("foo bar"));
}

#[test]
fn what_strings_and_comments_hold_is_not_code() {
    assert_eq!(java("foo.get(\"),(\", ')', 2).HERE;").as_deref(), Some("foo get/3"));
    assert_eq!(java("foo.get(1 /* ), */).HERE;").as_deref(), Some("foo get/1"));
    assert_eq!(java("say(\"foo.HERE\");"), None);
    assert_eq!(kotlin("foo.get(\"${bar(1, 2)})\").HERE").as_deref(), Some("foo get/1"));
    assert_eq!(kotlin("say(\"${foo.bar.HERE}\")").as_deref(), Some("foo bar"));
}

#[test]
fn kotlins_safe_calls_and_assertions_join_links() {
    assert_eq!(kotlin("foo?.bar?.HERE").as_deref(), Some("foo bar"));
    assert_eq!(kotlin("foo!!.bar()!!.HERE").as_deref(), Some("foo bar/0"));
}

#[test]
fn anything_else_is_no_chain() {
    for expression in ["\"text\".HERE;", "items[0].HERE;", "1.HERE;", "foo.items[0].bar.HERE;", ").HERE;"] {
        assert_eq!(java(expression), None, "{expression}");
    }
    assert_eq!(kotlin("for (i in 1..foo.HERE)").as_deref(), Some("foo"));
}

#[test]
fn new_is_a_word_of_its_own() {
    let after_new = |before: &str| is_after_new(before, before.len());
    assert!(after_new("return new "));
    assert!(after_new("new\n    "));
    assert!(!after_new("renew "));
    assert!(!after_new("new"));
    assert!(!after_new(""));
}
