use super::*;
use crate::JAVA;

fn kotlin(source: &str) -> Tree {
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&tree_sitter_kotlin_ng::LANGUAGE.into()).expect("a bundled grammar must load");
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
        assert_eq!(extended_type(&member(name), of), expected, "{name} of {of:?}");
    }
}

#[test]
fn the_type_of_a_member_is_the_one_written_or_its_values() {
    let tree = kotlin(MAPPERS);
    let told = |name: &str| {
        let found = free_member_type(KOTLIN, &tree, MAPPERS, &member(name))?;
        let steps: Vec<String> = found.steps.into_iter().map(|step| step.name).collect();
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
