use super::*;

/// The names, called ones with `()`, each with the types around it, those
/// without a value of them in brackets.
fn told(source: &str) -> Vec<String> {
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&tree_sitter_java::LANGUAGE.into()).unwrap();
    let tree = parser.parse(source, None).unwrap();
    assert!(!tree.root_node().has_error(), "{source}");
    let uses = uses_in_static_code(JAVA, &tree, source).into_iter();
    uses.map(|used| {
        let around = used.around.iter().map(|(name, has_value)| if *has_value { name.clone() } else { format!("[{name}]") });
        format!("{}{} {}", &source[used.range.clone()], if used.is_called { "()" } else { "" }, around.collect::<Vec<_>>().join(" "))
    })
    .collect()
}

#[test]
fn what_a_static_method_names_is_told() {
    for (source, expected) in [
        ("class A { static void main() { run(count); } }", vec!["run() [A]", "count [A]"]),
        ("class A { void main() { run(count); } }", vec![]),
        ("class A { static int a = first(); int b = second(); static { third(); } }", vec!["first() [A]", "third() [A]"]),
        // On something, or of something else.
        ("class A { static void main() { b.run(); this.run(); Runnable r = B::run; } }", vec!["b [A]"]),
        ("class A { static void main(Color c) { switch (c) { case RED: break; } } }", vec![]),
    ] {
        assert_eq!(told(source), expected, "{source}");
    }
}

#[test]
fn a_variable_of_the_method_is_not_told() {
    let source = "class A { static void main(int a) { int b = a; for (int c : d) { e = c; } run(f -> f + b); try { } catch (Error g) { h(g); } } }";
    assert_eq!(told(source), ["d [A]", "e [A]", "run() [A]", "h() [A]"]);
    // One of another method is no reason.
    assert_eq!(told("class A { A(int a) { } static void main() { a = 1; } }"), ["a [A]"]);
}

#[test]
fn a_type_in_another_has_a_value_of_that_unless_it_is_static() {
    for (source, expected) in [
        ("class A { static class B { void run() { go(); } } }", vec!["go() A.B [A]"]),
        ("class A { class B { void run() { go(); } } }", vec![]),
        ("class A { enum B { ONE; void run() { go(); } } }", vec!["go() A.B [A]"]),
        ("class A { record B(int c) { static void run() { go(); } } }", vec!["go() [A.B] [A]"]),
        ("interface A { class B { void run() { go(); } } int C = make(); }", vec!["go() A.B [A]", "make() [A]"]),
    ] {
        assert_eq!(told(source), expected, "{source}");
    }
}

#[test]
fn a_type_without_a_name_is_left_out() {
    assert_eq!(told("class A { static void main() { new Thread() { public void run() { go(); } }; } }"), Vec::<String>::new());
    assert_eq!(told("class A { static void main() { class B { void run() { go(); } } } }"), Vec::<String>::new());
}
