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
    chain(crate::kotlin_grammar::LANGUAGE.into(), &format!("fun run() {{\n    {expression}\n}}\n"))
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
fn an_index_is_a_call_of_get() {
    assert_eq!(java("items[0].HERE;").as_deref(), Some("items get/1"));
    assert_eq!(java("foo.items(1)[a[2]][3].bar.HERE;").as_deref(), Some("foo items/1 get/1 get/1 bar"));
    assert_eq!(kotlin("grid[1, 2]!!.HERE").as_deref(), Some("grid get/2"));
    assert_eq!(kotlin("prices[\"a]\"]?.HERE").as_deref(), Some("prices get/1"));
}

#[test]
fn a_kotlin_lambda_after_a_call_is_an_argument() {
    assert_eq!(kotlin("items.filter { it.a > 1 }.HERE").as_deref(), Some("items filter/1"));
    assert_eq!(kotlin("items.fold(0) { a, b -> a }.foo.HERE").as_deref(), Some("items fold/2 foo"));
    assert_eq!(kotlin("items\n        .map<Foo> { \"}\" }\n        .HERE").as_deref(), Some("items map/1"));
    assert_eq!(kotlin("items.find { true }?.HERE").as_deref(), Some("items find/1"));
}

#[test]
fn a_link_tells_where_its_arguments_are() {
    let given = |language: tree_sitter::Language, source: &str, end: usize| -> Vec<String> {
        let links = chain_before(&parse(language, source), source, end).unwrap();
        links.last().unwrap().given.iter().map(|range| source[range.clone()].to_string()).collect()
    };
    for (expression, expected) in [
        ("foo.bar(1, x -> x)", &["1", "x -> x"][..]),
        ("foo.bar( baz )", &["baz"]),
        ("foo.bar(\"a, b\")", &["\"a, b\""]),
        ("foo.bar(a, baz(1, 2))", &["a", "baz(1, 2)"]),
        ("foo.bar( )", &[]),
        ("foo.bar", &[]),
        ("foo[1]", &["1"]),
    ] {
        let source = format!("class A {{ int a = {expression}; }}");
        assert_eq!(given(tree_sitter_java::LANGUAGE.into(), &source, source.len() - 3), expected, "{expression}");
    }
    let source = "val a = foo.fold(0) { it }";
    assert_eq!(given(crate::kotlin_grammar::LANGUAGE.into(), source, source.len()), ["0", "{ it }"]);
}

/// Named by nothing, as an expression in parentheses is.
#[test]
fn a_string_starts_a_chain() {
    assert_eq!(java("\"text\".HERE;").as_deref(), Some(""));
    assert_eq!(java("\"a.b(\".trim().HERE;").as_deref(), Some(" trim/0"));
    assert_eq!(java("// \"text\".HERE;"), None);
}

#[test]
fn anything_else_is_no_chain() {
    for expression in ["1.HERE;", ").HERE;", "[0].HERE;", "items[].HERE;"] {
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
