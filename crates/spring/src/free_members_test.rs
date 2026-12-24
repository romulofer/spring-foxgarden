use super::*;
use crate::JAVA;
use crate::library_types::call;
use crate::lambda_names::lambda_names_test::as_written;

fn kotlin(source: &str) -> Tree {
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&crate::kotlin_grammar::LANGUAGE.into()).expect("a bundled grammar must load");
    parser.parse(source, None).expect("parse")
}

const MAPPERS: &str = "@file:JvmName(\"Mappers\")
package com.example.shop

import com.example.data.Customer

const val LIMIT = 10
val fallback = Order(1)
fun createOrder(id: Long): Order = Order(id)
fun Order.toDto() = OrderDto(id)
fun Order?.orEmpty(): Order = this ?: fallback
val Order.buyer: Customer get() = customer
fun Order.last() = buyer.last
private fun Order.secret() = 1
fun <T : Entity> T.saved(): T = this
fun <T> T.logged(): T = this
fun Any.toJson(): String = \"\"
fun List<Order>.total(): Int = 0
fun <T> List<T>.second(): T = this[1]

class Shop {
    fun Order.inside() = 1
    fun member() = 2
}
";

fn members(source: &str) -> Vec<FreeMember> {
    free_members(KOTLIN, Path::new("Mappers.kt"), &kotlin(source), source)
}

fn member(name: &str) -> FreeMember {
    members(MAPPERS).into_iter().find(|free| free.member.name == name).expect("declared")
}

#[test]
fn what_is_declared_outside_of_a_type_is_told_with_the_type_it_extends() {
    let told: Vec<(String, String, String)> = members(MAPPERS)
        .into_iter()
        .map(|free| (free.member.name, free.extends.first().cloned().unwrap_or_default(), free.member.type_text))
        .collect();
    let expected = [
        ("LIMIT", "", "Int"),
        ("fallback", "", "Order"),
        ("createOrder", "", "Order"),
        ("toDto", "Order", "OrderDto"),
        ("orEmpty", "Order", "Order"),
        ("buyer", "Order", "Customer"),
        ("last", "Order", ""),
        ("secret", "Order", "Int"),
        ("saved", "Entity", "T"),
        ("logged", "Any", "T"),
        ("toJson", "Any", "String"),
        ("total", "List<Order>", "Int"),
        ("second", "List<?>", "T"),
    ];
    let told: Vec<(&str, &str, &str)> = told.iter().map(|(name, of, type_)| (name.as_str(), of.as_str(), type_.as_str())).collect();
    assert_eq!(told, expected);
}

#[test]
fn a_member_is_imported_by_its_package_and_a_private_one_or_a_scripts_is_not() {
    assert_eq!(member("toDto").qualified_name, "com.example.shop.toDto");
    assert_eq!(member("toDto").visibility, Visibility::Everywhere);
    assert_eq!(member("secret").visibility, Visibility::File);
    assert_eq!(members("fun Order.toDto() = 1\n")[0].qualified_name, "toDto");
    let script = "fun Order.toDto() = 1\n";
    assert_eq!(free_members(KOTLIN, Path::new("build.gradle.kts"), &kotlin(script), script)[0].visibility, Visibility::File);
}

#[test]
fn a_java_file_has_none() {
    let source = "fun Order.toDto() = 1\n";
    assert!(free_members(JAVA, Path::new("A.java"), &kotlin(source), source).is_empty());
}

#[test]
fn a_member_extends_the_nearest_type_it_can() {
    let types = |types: &[&str]| types.iter().map(|name| name.to_string()).collect::<Vec<_>>();
    let order = types(&["Order", "Entity", "java.lang.Object"]);
    let list = types(&["List<Order>", "java.util.List<Order>", "java.util.Collection<Order>"]);
    for (name, of, expected) in [
        ("toDto", &order, Some(0)),
        ("saved", &order, Some(1)),
        ("logged", &order, Some(2)),
        ("toJson", &list, Some(2)),
        ("total", &order, None),
        ("total", &list, Some(0)),
        ("second", &list, Some(0)),
        ("total", &types(&["java.util.List<Order>"]), Some(0)),
        ("total", &types(&["kotlin.collections.List<Order>"]), Some(0)),
        ("total", &types(&["List<Customer>"]), None),
        ("total", &types(&["List"]), None),
        ("second", &types(&["Set<Order>"]), None),
        ("toDto", &list, None),
        ("toJson", &types(&[]), None),
    ] {
        assert_eq!(extended_type(&member(name), of, &|_| Vec::new()), expected, "{name} of {of:?}");
    }
}

#[test]
fn a_type_that_gives_what_it_holds_is_one_of_their_supertypes_too() {
    let source = "fun Iterable<Entity>.saved() = this\nfun MutableList<Entity>.filled() = this\nfun Map<Long, List<Entity>>.all() = this\n";
    let up_from = |name: &str| if name == "Order" { vec!["Order".to_string(), "Entity".to_string()] } else { vec![name.to_string()] };
    let extended = |at: usize, type_: &str| extended_type(&members(source)[at], &[type_.to_string()], &up_from);
    assert_eq!(extended(0, "kotlin.collections.Iterable<Order>"), Some(0));
    assert_eq!(extended(0, "Iterable<Entity>"), Some(0));
    assert_eq!(extended(0, "Iterable<Customer>"), None);
    // An `Entity` could be put into it.
    assert_eq!(extended(1, "MutableList<Order>"), None);
    assert_eq!(extended(2, "Map<Long, List<Order>>"), Some(0));
}

#[test]
fn what_an_object_declares_for_another_type_can_be_imported() {
    let source = "package shop
object Mapping {
    fun Order.toLine(): Line = Line()
    fun make() = 1
}
private object Hidden {
    fun Order.hidden() = 1
}
class Page {
    fun Order.inside() = 1
}
";
    let found = members(source);
    assert_eq!(found.iter().map(|free| free.qualified_name.as_str()).collect::<Vec<_>>(), ["shop.Mapping.toLine"]);
    let told = free_member_type(KOTLIN, &kotlin(source), source, &found[0], &call("toLine"), &["Order".to_string()]);
    assert_eq!(told.map(|found| found.type_name).as_deref(), Some("Line"));
    assert!(may_have_any(source));
}

#[test]
fn the_type_of_a_member_is_the_one_written_or_its_values() {
    let tree = kotlin(MAPPERS);
    let told = |name: &str| {
        let found = free_member_type(KOTLIN, &tree, MAPPERS, &member(name), &call(name), &[])?;
        // What is created may be told its type arguments by a step of its own.
        let steps: Vec<String> = found.steps.into_iter().filter(|step| step.kind != StepKind::Creation).map(|step| step.name).collect();
        Some((found.type_name, steps.join(".")))
    };
    for (name, type_name, steps) in [
        ("createOrder", "Order", ""),
        ("toDto", "OrderDto", ""),
        ("buyer", "Customer", ""),
        ("fallback", "Order", ""),
        // `buyer` alone is a member of the `Order` the function extends.
        ("last", "Order", "buyer.last"),
        ("total", "Int", ""),
    ] {
        assert_eq!(told(name), Some((type_name.to_string(), steps.to_string())), "{name}");
    }
}

#[test]
fn a_file_without_any_is_told_by_its_text() {
    assert!(may_have_any(MAPPERS));
    for line in [
        "fun a() = 1", "private suspend fun a() = 1", "fun <T> T.a() = 1", "fun<T> T.a() = 1", "@Suppress(\"x\") val a = 1",
        "internal var a = 1",
    ] {
        assert!(may_have_any(line), "{line}");
    }
    for source in [
        "", "package a.b\n\nimport a.fun\n", "data class A(val a: Int)\n", "class A {\n    fun a() = 1\n    val b = 2\n}\n",
        "// a fun one\n/*\n * a val\n */\ninterface A\n", "object A { val a = 1 }\n",
    ] {
        assert!(!may_have_any(source), "{source}");
    }
}

/// `fun <T> ok(data: T): Reply<T>`, which only a call of it can tell.
#[test]
fn a_generic_functions_type_is_told_by_what_it_is_given() {
    let source = "package shop
fun <T> ok(data: T): Reply<T> = Reply(data)
fun <T> List<T>.second(): T = this[1]
fun <T> T.logged(): T = this
fun <T : Entity> T.saved(): Reply<T> = Reply(this)
fun <K, V> Map<K, V>.other(key: K, value: V): Pair<V, K> = TODO()
val <T> List<T>.middle: T get() = this[size / 2]
fun Order.each(by: (Line) -> Unit) { }
fun <T, R> T.turned(by: (T) -> R): R = by(this)
fun inside(by: Rule<Order>) { }
fun <T> T.change(by: T.() -> Unit): T = this
fun <T> edit(first: T, by: Reply<T>.(Line) -> Unit) { }
fun plain(data: Order): Order = data
";
    let tree = kotlin(source);
    let free = |name: &str| members(source).into_iter().find(|free| free.member.name == name).expect("declared");
    let value = |written: &str| GivenValue { supertypes: Vec::new(),
        range: 0..0,
        is_function: written == "->",
        name: None,
        type_: (written != "->").then(|| ReceiverType {
            type_name: written.to_string(),
            source_name: String::new(),
            view: MemberView::Outside,
            in_this_file: false,
            library_names: Vec::new(),
            steps: Vec::new(),
            is_the_receivers: false, otherwise: None, excluded: Vec::new(),
        }),
    };
    let told = |name: &str, step: MemberStep, types: &[&str]| {
        let types: Vec<String> = types.iter().map(|name| name.to_string()).collect();
        free_member_type(KOTLIN, &tree, source, &free(name), &step, &types)
    };
    let called = |name: &str, given: &[&str]| MemberStep {
        arguments: Some(given.len()),
        given: given.iter().map(|written| value(written)).collect(),
        ..call(name)
    };
    let list = &["List<shop.Order>", "kotlin.collections.List<shop.Order>", "kotlin.Any"];
    for (name, given, types, expected) in [
        ("ok", &["shop.Order"][..], &[][..], "Reply<shop.Order>"),
        ("second", &[], list, "shop.Order"),
        ("second", &[], &["kotlin.collections.MutableList<shop.Order>", "kotlin.collections.List<shop.Order>"], "shop.Order"),
        ("logged", &[], &["Order", "Entity", "java.lang.Object"], "Order"),
        ("logged", &[], &["LocalDate", "java.time.LocalDate", "kotlin.Any"], "java.time.LocalDate"),
        ("saved", &[], &["Order", "Entity"], "Reply<Order>"),
        ("other", &["kotlin.Int", "Order"], &["Map<kotlin.Int, Order>"], "Pair<Order, kotlin.Int>"),
    ] {
        let found = told(name, called(name, given), types).map(|found| found.library_names.first().filter(|name| name.contains('.')).cloned().unwrap_or(found.type_name));
        assert!(found.as_deref().is_some_and(|found| found.ends_with(expected)), "{name}: {found:?}, not {expected}");
    }
    assert_eq!(told("middle", MemberStep { arguments: None, ..call("middle") }, list).unwrap().type_name, "Order");

    let of_lambda = |name: &str, types: &[&str]| {
        let kind = StepKind::LambdaParameter(fg_extension::LambdaParameter { function: 0, index: 0, count: 1, otherwise: None });
        told(name, MemberStep { kind, ..called(name, &["->"]) }, types)
    };
    assert_eq!(of_lambda("each", &["Order"]).unwrap().type_name, "Line");
    assert_eq!(of_lambda("turned", &["Line"]).unwrap().type_name, "Line");
    let of_receiver = |name: &str, given: &[&str], types: &[&str]| {
        let kind = StepKind::LambdaReceiver { function: given.len() - 1 };
        told(name, MemberStep { kind, ..called(name, given) }, types).map(|found| found.type_name)
    };
    assert_eq!(of_receiver("change", &["->"], &["Order"]).as_deref(), Some("Order"));
    assert_eq!(of_receiver("edit", &["Order", "->"], &[]).as_deref(), Some("Reply<Order>"));
    assert_eq!(of_receiver("each", &["->"], &["Order"]), None);
    let by_rule = of_lambda("inside", &[]).unwrap();
    assert_eq!((by_rule.type_name.as_str(), &by_rule.steps[0].kind), ("Rule<Order>", &StepKind::ValueTaken { index: 0, count: 1 }));

    let depends = |name: &str, given: &[&str]| free_member_depends_on_arguments(KOTLIN, &tree, source, &free(name), &called(name, given));
    assert!(depends("ok", &["_"]) && !depends("plain", &["_"]) && !depends("second", &[]));
}

#[test]
fn a_function_tells_the_lambda_it_is_given() {
    let declared = members("fun order(by: Order.() -> Unit) = Order()\nfun Order.edit(id: Int = 1, by: () -> Unit) { }\nfun find(id: Int, by: () -> Unit) { }\nval by: () -> Unit = { }\n");
    let given: Vec<&str> = declared.iter().filter(|free| free.member.lambda.is_some()).map(|free| free.member.name.as_str()).collect();
    assert_eq!(given, ["order", "edit", "find"]);
    assert_eq!(as_written(&declared[2].member.lambda), "() { }");
}
