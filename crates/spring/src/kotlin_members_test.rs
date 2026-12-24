use super::*;
use crate::lambda_names::lambda_names_test::as_written;

/// Parses with this extension's own grammar — in real use the editor does
/// the parsing, so what these tests need is any tree of the right grammar.
fn parser(language: tree_sitter::Language) -> tree_sitter::Parser {
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&language).expect("a bundled grammar must load");
    parser
}

fn parsed(source: &str) -> Tree {
    let mut parser = parser(crate::kotlin_grammar::LANGUAGE.into());
    parser.parse(source, None).expect("parse")
}

#[test]
fn kotlin_enclosing_class_finds_the_class_the_cursor_sits_in() {
    let source = "class Foo {\n    fun run() {\n    }\n}\n";
    let tree = parsed(source);
    let cursor = source.find("run").unwrap();
    assert_eq!(kotlin_enclosing_class(&tree, source, cursor), Some("Foo".to_string()));
}

#[test]
fn kotlin_enclosing_class_returns_none_outside_any_class() {
    let source = "// just a comment\n";
    let tree = parsed(source);
    assert_eq!(kotlin_enclosing_class(&tree, source, 0), None);
}

#[test]
fn kotlin_superclass_name_finds_a_delegated_constructor_call() {
    let source = "class Foo : Bar() {\n}\n";
    let tree = parsed(source);
    assert_eq!(kotlin_superclass_name(&tree, source, "Foo"), Some("Bar".to_string()));
}

#[test]
fn kotlin_superclass_name_finds_a_plain_interface_type() {
    let source = "class Foo : Baz {\n}\n";
    let tree = parsed(source);
    assert_eq!(kotlin_superclass_name(&tree, source, "Foo"), Some("Baz".to_string()));
}

#[test]
fn kotlin_superclass_name_strips_generics_and_package_qualification() {
    let source = "class Foo : java.util.ArrayList<String>() {\n}\n";
    let tree = parsed(source);
    assert_eq!(
        kotlin_superclass_name(&tree, source, "Foo"),
        Some("ArrayList".to_string())
    );
}

#[test]
fn kotlin_superclass_name_is_none_with_no_delegation_specifiers() {
    let source = "class Foo {\n}\n";
    let tree = parsed(source);
    assert_eq!(kotlin_superclass_name(&tree, source, "Foo"), None);
}

#[test]
fn kotlin_properties_in_class_body_finds_explicit_and_inferred_typed_properties() {
    let source = "class Foo {\n    val x: Int = 0\n    var y = Bar()\n}\n";
    let tree = parsed(source);
    let class_node = KOTLIN_TYPES.find(&tree, source, "Foo").unwrap();
    let body = child_by_kind(class_node, "class_body").unwrap();

    let mut props = kotlin_properties_in_class_body(body, source, true);
    props.sort_by(|a, b| a.name.cmp(&b.name));
    assert_eq!(
        props,
        vec![
            FieldInfo {
                name: "x".to_string(),
                java_type: "Int".to_string(),
                is_final: true
            },
            FieldInfo {
                name: "y".to_string(),
                java_type: "Bar".to_string(),
                is_final: false
            },
        ]
    );
}

/// The types of `Foo`'s properties, declared by `body`, by name.
fn property_types(body: &str) -> Vec<(String, String)> {
    let source = format!("class Foo {{\n{body}\n}}\n");
    let tree = parsed(&source);
    let properties = kotlin_properties_in_type(&tree, &source, "Foo", true);
    properties.into_iter().map(|p| (p.name, p.java_type)).collect()
}

#[test]
fn a_property_without_a_declared_type_takes_its_literals() {
    for (initializer, expected) in [
        ("1", "Int"),
        ("-1", "Int"),
        ("1_000", "Int"),
        ("0xFF", "Int"),
        ("0b101", "Int"),
        ("1L", "Long"),
        ("3_000_000_000", "Long"),
        ("0xFFFFFFFF", "Long"),
        ("1.5", "Double"),
        ("-1.5f", "Float"),
        ("true", "Boolean"),
        ("false", "Boolean"),
        ("'c'", "Char"),
        ("\"text\"", "String"),
        ("\"\"\"text\"\"\"", "String"),
        ("/* why */ 1", "Int"),
        ("Box<Foo>()", "Box<Foo>"),
        ("Box<Foo>(1)", "Box<Foo>"),
        ("listOf<Foo>()", "List<Foo>"),
        ("mutableMapOf<Int, Foo>()", "MutableMap<Int, Foo>"),
    ] {
        assert_eq!(property_types(&format!("val x = {initializer}")), [("x".into(), expected.into())], "{initializer}");
    }
}

#[test]
fn a_lazy_property_and_one_with_a_getter_have_their_values_type() {
    for declaration in [
        "val x by lazy { 1 }",
        "val x by lazy(LOCK) {\n        other()\n        1 // one\n    }",
        "val x get() = 1",
        "val x\n        get() = 1",
        "val x get() { return 1 }",
    ] {
        assert_eq!(property_types(declaration), [("x".into(), "Int".into())], "{declaration}");
    }
}

/// Nothing is guessed, but the property is there all the same.
#[test]
fn a_property_whose_type_is_not_told_is_listed_without_one() {
    for declaration in [
        "val x = someFunction()",
        "val x = 1u",
        "val x = 1 + y",
        "val x = -y",
        "val x by lazy { y }",
        "val x by lazy { }",
        "val x by observed { 1 }",
        "val x by lazyish { 1 }",
        "val x = Box<Foo>(1).other()",
        "val x = Box<Foo>(1) + (2)",
        "val x get() = y",
        "lateinit var x",
    ] {
        assert_eq!(property_types(declaration), [("x".into(), String::new())], "{declaration}");
    }
}

#[test]
fn a_function_with_an_expression_body_is_not_taken_for_unit() {
    let source = "class Foo {\n    fun a() = 1\n    fun b() = other()\n    fun c() = Bar()\n    fun d(): Long = 1\n    fun e() {}\n}\n";
    let tree = parsed(source);
    let functions = kotlin_functions_in_type(&tree, source, "Foo");
    let types: Vec<(&str, &str)> = functions.iter().map(|f| (f.name.as_str(), f.return_type.as_str())).collect();
    assert_eq!(types, [("a", "Int"), ("b", ""), ("c", "Bar"), ("d", "Long"), ("e", "Unit")]);
}

#[test]
fn an_object_has_members_of_its_own() {
    let source = "class Foo {\n    object Registry {\n        val size: Int = 0\n        fun clear() {}\n    }\n}\n";
    let tree = parsed(source);
    let cursor = source.find("clear").unwrap();
    assert_eq!(kotlin_enclosing_class(&tree, source, cursor), Some("Foo.Registry".to_string()));
    assert_eq!(kotlin_properties_in_type(&tree, source, "Registry", true).len(), 1);
    assert_eq!(kotlin_functions_in_type(&tree, source, "Registry").len(), 1);
}

#[test]
fn kotlin_properties_in_type_includes_constructor_promoted_properties() {
    let source = "class Foo(val x: Int, var y: String, z: Boolean) {\n    val w: Bar = Bar()\n}\n";
    let tree = parsed(source);

    let mut props = kotlin_properties_in_type(&tree, source, "Foo", true);
    props.sort_by(|a, b| a.name.cmp(&b.name));
    let names: Vec<&str> = props.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, vec!["w", "x", "y"]);
    assert!(props.iter().find(|f| f.name == "x").unwrap().is_final);
    assert!(!props.iter().find(|f| f.name == "y").unwrap().is_final);
}

#[test]
fn kotlin_properties_in_type_returns_empty_for_an_unknown_type() {
    let source = "class Foo {\n    val x: Int = 0\n}\n";
    let tree = parsed(source);
    assert_eq!(kotlin_properties_in_type(&tree, source, "NoSuchType", true), vec![]);
}

#[test]
fn kotlin_functions_in_type_excludes_private_functions() {
    let source = "class Foo {\n    fun run() {\n    }\n    private fun hidden() {\n    }\n}\n";
    let tree = parsed(source);

    let functions = kotlin_functions_in_type(&tree, source, "Foo");
    assert_eq!(functions.len(), 1);
    assert_eq!(functions[0].name, "run");
}

#[test]
fn all_kotlin_functions_in_type_includes_private_functions() {
    let source = "class Foo {\n    fun run() {\n    }\n    private fun hidden() {\n    }\n}\n";
    let tree = parsed(source);

    let functions = all_kotlin_functions_in_type(&tree, source, "Foo");
    let names: Vec<&str> = functions.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, vec!["run", "hidden"]);
}

#[test]
fn kotlin_functions_in_type_reads_return_type_and_parameters() {
    let source = "class Foo {\n    fun compute(a: Int, b: String): Bar {\n        return Bar()\n    }\n}\n";
    let tree = parsed(source);

    let functions = kotlin_functions_in_type(&tree, source, "Foo");
    assert_eq!(functions.len(), 1);
    assert_eq!(functions[0].return_type, "Bar");
    assert_eq!(
        functions[0].params,
        vec![
            ("Int".to_string(), "a".to_string()),
            ("String".to_string(), "b".to_string())
        ]
    );
}

#[test]
fn a_function_is_called_with_the_lambda_it_is_given_last() {
    let given = |params: &str| {
        let source = format!("class Foo {{\n    fun edit({params}) {{\n    }}\n}}\n");
        as_written(&kotlin_functions_in_type(&parsed(&source), &source, "Foo")[0].lambda)
    };
    for params in [
        "by: Order.() -> Unit",
        "by: ((Order) -> Unit)?",
        "by: suspend () -> Unit",
        "crossinline by: () -> Unit",
        "id: Long = 1, name: String = title(), by: () -> Unit",
        "vararg ids: Long, by: (Long) -> Unit",
        "by: Consumer<Order>",
        "by: Runnable",
    ] {
        assert_eq!(given(params), "{ }", "{params}");
    }
    for params in [
        "",
        "id: Long",
        "by: () -> Unit, id: Long",
        "by: () -> Unit = { }",
        "vararg by: () -> Unit",
        "orders: List<() -> Unit>",
    ] {
        assert_eq!(given(params), "", "{params}");
    }
    // Something else has to be given before it.
    for params in ["id: Long, by: () -> Unit", "id: Long = 1, name: String, by: () -> Unit"] {
        assert_eq!(given(params), "() { }", "{params}");
    }
    assert_eq!(given("by: (index: Int, Order) -> Unit"), "{ index, order -> }");
    assert_eq!(given("first: Int, by: Order.(Int, Line) -> Unit"), "() { i, line -> }");
}

#[test]
fn kotlin_functions_in_type_defaults_to_unit_with_no_explicit_return_type() {
    let source = "class Foo {\n    fun run() {\n    }\n}\n";
    let tree = parsed(source);

    let functions = kotlin_functions_in_type(&tree, source, "Foo");
    assert_eq!(functions[0].return_type, "Unit");
}

/// The receiver of an extension function is a type too, but it comes before
/// the name; the return type is the one after the parameter list.
#[test]
fn an_extension_functions_return_type_is_not_its_receiver() {
    for (source, expected) in [("fun String.shout(): Int = 1\n", "Int"), ("fun quiet() /* note */ { }\n", "Unit")] {
        let tree = parsed(source);
        let function = child_by_kind(tree.root_node(), "function_declaration").unwrap();
        assert_eq!(kotlin_function_signature(function, source, true).unwrap().return_type, expected);
    }
}

/// `this.shout()` does not compile in `Foo`: a `String` has it.
#[test]
fn an_extension_is_not_a_member_of_the_type_it_is_declared_in() {
    let source = "class Foo {\n    fun String.shout() {}\n    val String.size: Int get() = 1\n    fun run(): String = \"\"\n    val own: String = \"\"\n}\n";
    let tree = parsed(source);
    let functions: Vec<_> = all_kotlin_functions_in_type(&tree, source, "Foo").into_iter().map(|f| f.name).collect();
    let properties: Vec<_> = kotlin_properties_in_type(&tree, source, "Foo", true).into_iter().map(|p| p.name).collect();
    assert_eq!((functions, properties), (vec!["run".to_string()], vec!["own".to_string()]));
}

#[test]
fn an_annotation_argument_mentioning_private_does_not_hide_a_function() {
    let source = "class Foo {\n    @Suppress(\"privateApi\") fun open() {}\n    private fun hidden() {}\n}\n";
    let tree = parsed(source);
    let names: Vec<String> = kotlin_functions_in_type(&tree, source, "Foo").into_iter().map(|f| f.name).collect();
    assert_eq!(names, ["open"]);
}

#[test]
fn kotlin_properties_in_type_skips_private_properties_unless_unfiltered() {
    let source = "class Foo(private val hidden: Int, val shown: Int) {\n    private val secret: String = \"\"\n    val open: String = \"\"\n}\n";
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&crate::kotlin_grammar::LANGUAGE.into()).unwrap();
    let tree = parser.parse(source, None).unwrap();
    let mut outside: Vec<_> = kotlin_properties_in_type(&tree, source, "Foo", false)
        .into_iter()
        .map(|p| p.name)
        .collect();
    outside.sort();
    assert_eq!(outside, vec!["open", "shown"]);
    assert_eq!(kotlin_properties_in_type(&tree, source, "Foo", true).len(), 4);
}

/// As kotlin-language-server 1.3.13 writes them.
#[test]
fn a_function_a_server_describes_is_read() {
    let told = |described: &str| described_function(described).map(|function| (function.name, function.params.len(), as_written(&function.lambda)));
    for (described, name, params, lambda) in [
        ("fun csrf(by: Dsl.() -> Unit): Unit", "csrf", 1, "{ }"),
        ("fun pair(a: Int, by: (order: Order, Int) -> Boolean): Unit", "pair", 2, "() { order, i -> }"),
        ("fun opt(a: Int = ..., by: (Order) -> Unit): Unit", "opt", 2, "{ }"),
        ("inline fun <T> Iterable<T>.filterIndexed(predicate: (index: Int, T) -> Boolean): List<T>", "filterIndexed", 1, "{ index, t -> }"),
        ("inline fun <T, C : MutableCollection<in T>> Iterable<T>.filterTo(destination: C, predicate: (T) -> Boolean): C", "filterTo", 2, "() { }"),
        ("fun <T : Any> Iterable<T?>.filterNotNull(): List<T>", "filterNotNull", 0, ""),
        ("fun hashCode(): Int", "hashCode", 0, ""),
        ("fun charge(order: Order!): Unit", "charge", 1, ""),
    ] {
        assert_eq!(told(described), Some((name.to_string(), params, lambda.to_string())), "{described}");
    }
    for described in ["val size: Int", "class Order", "", "java.lang.String"] {
        assert_eq!(told(described), None, "{described}");
    }
}
