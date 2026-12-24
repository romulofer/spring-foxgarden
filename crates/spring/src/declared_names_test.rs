use super::*;

fn parse(language_id: &str, source: &str) -> Tree {
    let mut parser = tree_sitter::Parser::new();
    let grammar = if language_id == JAVA { tree_sitter_java::LANGUAGE } else { crate::kotlin_grammar::LANGUAGE };
    parser.set_language(&grammar.into()).expect("a bundled grammar must load");
    parser.parse(source, None).expect("parse")
}

/// The names for the `x` that ends `body`, a statement of a method.
fn names(language_id: &str, body: &str) -> Option<Vec<String>> {
    let run = if language_id == JAVA { "void run()" } else { "fun run()" };
    let source = format!("class Shop {{\n    {run} {{\n        {body}\n    }}\n}}\n");
    let byte = source.find(body).unwrap() + body.rfind('x').unwrap();
    declared_names(language_id, &parse(language_id, &source), &source, byte)
}

#[test]
fn a_java_variable_is_named_after_its_type() {
    for (body, expected) in [
        ("Order x", &["order"][..]),
        ("OrderItemService x", &["orderItemService", "itemService", "service"]),
        ("final shop.api.OrderDto x", &["orderDto", "dto"]),
        ("URLParser x", &["urlParser", "parser"]),
        ("UUID x", &["uuid"]),
        ("Order[] x", &["orders"]),
        ("Order... x", &["orders"]),
        ("Map.Entry<String, Order> x", &["entry"]),
        ("Class<?> x", &["clazz"]),
        ("for (Order x", &["order"]),
        ("foo(a -> 1); try (Reader x", &["reader"]),
        ("if (o instanceof Order x", &["order"]),
    ] {
        assert_eq!(names(JAVA, body).as_deref(), Some(expected.iter().map(|name| name.to_string()).collect::<Vec<_>>().as_slice()), "{body}");
    }
}

#[test]
fn a_java_collection_is_named_after_what_it_holds() {
    for (body, expected) in [
        ("List<Order> x", &["orders", "list"][..]),
        ("java.util.Set<? extends shop.Category> x", &["categories", "set"]),
        ("List<Address> x", &["addresses", "list"]),
        ("List<Day> x", &["days", "list"]),
        ("List<Map<String, Order>> x", &["maps", "list"]),
        ("List x", &["list"]),
        ("Optional<Order> x", &["optional", "order"]),
        ("Map<String, Order> x", &["map"]),
    ] {
        assert_eq!(names(JAVA, body).as_deref(), Some(expected.iter().map(|name| name.to_string()).collect::<Vec<_>>().as_slice()), "{body}");
    }
}

#[test]
fn a_name_no_type_tells_of_is_new_all_the_same() {
    for body in ["int x", "var x", "long[] x", "class x", "record x"] {
        assert_eq!(names(JAVA, body), Some(Vec::new()), "{body}");
    }
    for body in ["val x", "var x", "class x", "object x", "fun f(x: Int) {}", "class A(val a: Int, x: Int)"] {
        assert_eq!(names(KOTLIN, body), Some(Vec::new()), "{body}");
    }
}

#[test]
fn what_is_no_new_name_has_none() {
    for body in [
        "x", "return x", "new x", "foo x", "if (foo x", "a > x", "a < b && c > x", "foo(x", "Order.x", "Order\n        x", "@Bean x",
        "// Order x", "\"Order x\"", "class A extends Base x", "class A x", "new Order x", "case x", "List<x", "a = x", "Order::x",
    ] {
        assert_eq!(names(JAVA, body), None, "{body}");
    }
    for body in ["x", "return x", "val a = x", "foo(x", "order.x", "val a: x", "// val x", "fun f(a: Int = x) {}"] {
        assert_eq!(names(KOTLIN, body), None, "{body}");
    }
    assert_eq!(declared_names(JAVA, &parse(JAVA, "import x"), "import x", 7), None);
    assert_eq!(declared_names("python", &parse(JAVA, "Order x"), "Order x", 6), None);
}

#[test]
fn a_name_that_is_taken_gets_a_number() {
    let name = |source: &str| {
        let byte = source.find("Order x").unwrap() + "Order ".len();
        declared_names(JAVA, &parse(JAVA, source), source, byte).unwrap().remove(0)
    };
    let in_method = |body: &str| name(&format!("class Shop {{ Order field; void run(int id) {{ {body} }} void other(Order order) {{}} }}"));

    assert_eq!(in_method("Order x;"), "order");
    assert_eq!(in_method("Order order = null; Order x;"), "order2");
    assert_eq!(in_method("Order order = null, order2; if (id > 1) { Order x; }"), "order3");
    assert_eq!(in_method("for (Order order : all) { Order x; }"), "order2");
    assert_eq!(in_method("{ Order order; } Order x;"), "order", "a block that is over");
    assert_eq!(in_method("each(order -> { Order x; });"), "order2");
    assert_eq!(in_method("each((order, line) -> { Order x; });"), "order2");
    assert_eq!(name("class Shop { void run(Order order, Order x) {} }"), "order2");
    assert_eq!(name("class Shop { Order x; private final Order order; void run(int id) {} }"), "order2");
    assert_eq!(name("class Shop { Order order; void run(Order x) {} }"), "order", "a parameter may hide a field");
}

#[test]
fn kotlin_writes_a_parameter_with_its_type() {
    assert_eq!(kotlin_parameters_of("OrderService"), ["orderService: OrderService", "service: OrderService"]);
    assert_eq!(kotlin_parameters_of("Object"), Vec::<String>::new());
}
