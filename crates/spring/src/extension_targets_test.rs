use super::*;
use crate::JAVA;

/// What the word after the `|` in `body` may name: `Order.toDto`, with the
/// members that lead to the type before a `.`.
fn told(body: &str) -> Vec<String> {
    let marked = format!("import shop.Order\n\nclass Shop(val http: Http) {{\n    fun run(order: Order?, orders: List<Order>) {{\n        {body}\n    }}\n}}\n");
    let byte = marked.find('|').expect("a caret");
    let source = marked.replacen('|', "", 1);
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&crate::kotlin_grammar::LANGUAGE.into()).expect("a bundled grammar must load");
    let tree = parser.parse(&source, None).expect("parse");
    assert!(extension_targets(JAVA, &tree, &source, byte).is_empty());
    let written = |CallTarget { owner, name, .. }: CallTarget| {
        let is_by_name = owner.view == MemberView::StaticInside;
        assert_eq!(is_by_name || owner.view == MemberView::Inside, owner.type_name == "Shop", "{owner:?}");
        let steps: String = owner.steps.iter().map(|step| format!(".{}", step.name)).collect();
        format!("{}{}{steps}.{name}", if is_by_name { "static " } else { "" }, owner.type_name)
    };
    let needed = extension_targets(KOTLIN, &tree, &source, byte).into_iter();
    needed.flat_map(|alternatives| alternatives.into_iter().map(written).collect::<Vec<_>>()).collect()
}

#[test]
fn an_operator_names_the_function_it_stands_for() {
    for (body, expected) in [
        ("order!!.line |+ 1", &["Order.line.plus"][..]),
        ("order |+= 1", &["Order.plusAssign", "Order.plus"]),
        ("order |..< order", &["Order.rangeUntil"]),
        ("order |>= order", &["Order.compareTo"]),
        ("1 |in order", &["Order.contains"]),
        ("if (1 |!in order) { }", &["Order.contains"]),
        ("for (line |in order) { }", &["Order.iterator"]),
        ("|-order", &["Order.unaryMinus"]),
        ("|!order", &["Order.not"]),
        ("order|++", &["Order.inc"]),
        ("order|[1]", &["Order.get"]),
        ("order|[1] = 2", &["Order.set"]),
        ("order|[1] += 2", &["Order.get", "Order.set"]),
        ("val own |by order", &["Order.getValue"]),
        ("var own: Int |by order", &["Order.getValue", "Order.setValue"]),
        ("order |== order", &[]),
        ("order|!!", &[]),
        ("order |&& order", &[]),
        ("val own |= order", &[]),
    ] {
        assert_eq!(told(body), expected, "{body}");
    }
}

#[test]
fn a_function_is_looked_for_in_the_type_it_is_called_on() {
    for (body, expected) in [
        ("order.|toDto()", "Order.toDto"),
        ("order?.|toDto(1)", "Order.toDto"),
        ("order\n            ?.|toDto { it }", "Order.toDto"),
        ("order!!.line.|toDto()", "Order.line.toDto"),
        ("print(order.|dto)", "Order.dto"),
        ("16.|dp", "Int.dp"),
        ("\"a\".|toDto()", "String.toDto"),
        ("order |shouldBe order", "Order.shouldBe"),
        ("orders.map(Order::|toDto)", "Order.toDto"),
        ("order::|toDto", "Order.toDto"),
        ("this.|toDto()", "Shop.toDto"),
        ("|launch { }", "Shop.launch"),
        ("|launch(1)", "Shop.launch"),
    ] {
        assert_eq!(told(body)[0], expected, "{body}");
    }
}

#[test]
fn a_value_that_is_called_names_its_invoke() {
    assert_eq!(told("|http { }"), ["Shop.http", "static Shop.http", "Http.invoke"]);
    assert_eq!(told("|http(1)"), ["Shop.http", "static Shop.http", "Http.invoke"]);
    assert_eq!(told("this.|http { }"), ["Shop.http", "Shop.http.invoke"]);
    // A property may have a value to call as well.
    assert_eq!(told("order.|toDto()"), ["Order.toDto", "Order.toDto.invoke"]);
    assert_eq!(told("|http"), ["Shop.http", "static Shop.http"]);
    assert_eq!(told("|http.csrf { }"), ["Shop.http", "static Shop.http"]);
}

#[test]
fn what_names_no_function_has_none() {
    for body in ["val |own = 1", "\"|own\"", "// |own", "val own: |Order", "missing().|toDto()"] {
        let told = told(body);
        assert!(told.iter().all(|told| told.contains("missing")), "{body}: {told:?}");
    }
}
