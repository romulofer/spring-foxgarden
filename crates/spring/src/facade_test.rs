use super::*;

#[test]
fn a_file_has_the_name_it_is_given_or_its_own() {
    let named = |path: &str, source: &str| name_of(Path::new(path), source);
    assert_eq!(named("shop/Orders.kt", "package shop\nfun a() = 1\n"), "OrdersKt");
    assert_eq!(named("order-dates.kt", ""), "Order_datesKt");
    assert_eq!(named("Orders.kt", "@file:JvmName(\"Mappers\")\npackage shop\n"), "Mappers");
    assert_eq!(named("Orders.kt", "// All of them.\n@file:[JvmName(\"Mappers\") JvmMultifileClass]\n\npackage shop\n"), "Mappers");
    // Of a function.
    assert_eq!(named("Orders.kt", "package shop\n@JvmName(\"other\")\nfun a() = 1\n"), "OrdersKt");
}

#[test]
fn only_a_name_that_no_type_of_the_file_has_is_the_files() {
    let is_it = |source: &str, name: &str| {
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&crate::kotlin_grammar::LANGUAGE.into()).unwrap();
        is_of(&parser.parse(source, None).unwrap(), source, name)
    };
    assert!(is_it("fun a() = 1\n", "OrdersKt"));
    assert!(!is_it("fun a() = 1\n", "Orders"));
    assert!(!is_it("class OrdersKt\nfun a() = 1\n", "OrdersKt"));
    assert!(is_it("@file:JvmName(\"Orders\")\nfun a() = 1\n", "Orders"));
    assert!(!is_it("@file:JvmName(\"Orders\")\nfun a() = 1\n", "OrdersKt"));
}
