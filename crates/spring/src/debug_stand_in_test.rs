use super::*;
use crate::{JAVA, KOTLIN};

const ORDERS: &str = "package shop.api

data class Order(val id: Int) {
    class Line(val count: Int)
}

fun Order.isNew() = id == 0

/** Of all. */
object Prices {
    val base = 1
}
val limit = 2
";

/// The class java-debug takes each line of `text` to be in.
fn classes(text: &str) -> Vec<String> {
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&tree_sitter_java::LANGUAGE.into()).unwrap();
    let tree = parser.parse(text, None).unwrap();
    assert!(!tree.root_node().has_error(), "{text}");
    let mut lines = vec![String::new(); text.lines().count()];
    let root = tree.root_node();
    for class in root.children(&mut root.walk()).filter(|node| node.kind() == "class_declaration") {
        let name = &text[class.child_by_field_name("name").unwrap().byte_range()];
        let body = class.child_by_field_name("body").unwrap().child(1).unwrap().child_by_field_name("body").unwrap();
        for call in body.children(&mut body.walk()).filter(|node| node.kind() == "expression_statement") {
            lines[call.start_position().row] = name.to_string();
        }
    }
    lines
}

#[test]
fn each_line_is_in_the_class_it_is_compiled_into() {
    let text = stand_in(KOTLIN, Path::new("shop/orders.kt"), ORDERS).unwrap();
    assert!(text.starts_with("package shop.api;"), "{text}");
    let expected = [
        "OrdersKt", "OrdersKt", "Order", "Order", "Order", "OrdersKt", "OrdersKt", "OrdersKt", "OrdersKt", "Prices", "Prices",
        "Prices", "OrdersKt",
    ];
    assert_eq!(classes(&text)[..13], expected);
}

#[test]
fn a_file_without_a_package_or_any_text_has_one_too() {
    let text = stand_in(KOTLIN, Path::new("Main.kt"), "fun main() {\n}\n").unwrap();
    assert_eq!(classes(&text)[..2], ["MainKt", "MainKt"]);
    assert!(stand_in(KOTLIN, Path::new("Main.kt"), "").is_some());
    assert_eq!(stand_in(JAVA, Path::new("Main.java"), "class Main {}"), None);
}

#[test]
fn a_file_is_looked_for_by_its_name_and_by_its_classes() {
    let names = source_names(KOTLIN, Path::new("anywhere/orders.kt"), ORDERS);
    assert_eq!(names[0], "shop/api/orders.kt");
    for name in ["shop/api/Order", "shop/api/Order$Line", "shop/api/Prices", "shop/api/OrdersKt"] {
        assert!(names.iter().any(|known| known == name), "{name} in {names:?}");
    }
    assert_eq!(source_names(KOTLIN, Path::new("Main.kt"), "fun main() {}\n"), ["Main.kt", "MainKt"]);
    assert_eq!(source_names(JAVA, Path::new("Main.java"), "class Main {}"), [""; 0]);
}

#[test]
fn a_file_that_shares_its_class_with_others_has_its_own_part_of_it() {
    let source = "@file:JvmName(\"Orders\")\n@file:JvmMultifileClass\npackage shop\nfun a() = 1\n";
    let path = Path::new("dates.kt");
    assert!(stand_in(KOTLIN, path, source).unwrap().contains("class Orders__DatesKt{"));
    assert!(source_names(KOTLIN, path, source).iter().any(|name| name == "shop/Orders__DatesKt"));
}

#[test]
fn what_the_compiler_made_up_is_not_shown() {
    let shown = |name: &str| variable_name(KOTLIN, name);
    for made_up in ["$i$f$filter", "$i$a$-filter-Shop$total$1", "element$iv$iv", "$this$filter$iv", "$completion"] {
        assert_eq!(shown(made_up).as_deref(), Some(""), "{made_up}");
    }
    assert_eq!(shown("$this$toDto").as_deref(), Some("this@toDto"));
    assert_eq!(shown("$this_apply").as_deref(), Some("this@apply"));
    assert_eq!(shown("$this$sell_u24lambda_u242").as_deref(), Some("this@lambda"));
    assert_eq!(shown("$limit").as_deref(), Some("limit"), "what a lambda has of the function around it");
    assert_eq!(shown("order"), None);
    assert_eq!(variable_name(JAVA, "$i$f$filter"), None);
}
