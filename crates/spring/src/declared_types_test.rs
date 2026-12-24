use super::*;

fn told(language_id: &str, path: &str, source: &str) -> Vec<(String, Visibility)> {
    let types = declared_types(language_id, Path::new(path), source);
    types.into_iter().map(|free| (free.qualified_name, free.visibility)).collect()
}

fn expected(names: &[(&str, Visibility)]) -> Vec<(String, Visibility)> {
    names.iter().map(|(name, visibility)| (name.to_string(), *visibility)).collect()
}

#[test]
fn a_java_files_types_are_told_with_where_they_can_be_used() {
    let source = "/*
class InAComment {}
*/ // class AfterIt {}
package com.example.shop; // the shop
import java.util.List;

/** class Documented {} */
@Entity @Table(name = \"orders\")
public final class Order<T extends Item> implements Priced {
    public static class Line {}
    String text = \"\"\"
class InAString {}
        \"\"\";
}
@Data class Helper {}
sealed interface Priced permits Order {}
public enum Status { OPEN }
public record Pair(int a, int b) {}
public @interface Marked {}
";
    let all = [
        ("com.example.shop.Order", Visibility::Everywhere),
        ("com.example.shop.Helper", Visibility::Package),
        ("com.example.shop.Priced", Visibility::Package),
        ("com.example.shop.Status", Visibility::Everywhere),
        ("com.example.shop.Pair", Visibility::Everywhere),
        ("com.example.shop.Marked", Visibility::Everywhere),
    ];
    assert_eq!(told(JAVA, "Order.java", source), expected(&all));
    assert_eq!(told(JAVA, "Order.java", &source.replace('\n', "\r\n")), expected(&all));
    assert_eq!(told(JAVA, "Main.java", "public class Main {}"), expected(&[("Main", Visibility::Everywhere)]));
    assert_eq!(told("python", "main.py", "class Main:\n"), []);
}

#[test]
fn a_kotlin_files_types_are_told_with_where_they_can_be_used() {
    let source = "@file:JvmName(\"Shop\")
package shop

import shop.api.Dto

data class Order(val id: Long)
@Service class Orders
internal enum class Status { OPEN }
private class Secret
object Registry { class Entry }
fun interface Handler { fun handle() }
typealias Names = List<String>
@JvmInline value class Id(val value: Long)
fun create(): Any = object : Any() {}
val made = object : Any() {}
fun type() = Order::class
";
    let all = [
        ("shop.Order", Visibility::Everywhere),
        ("shop.Orders", Visibility::Everywhere),
        ("shop.Status", Visibility::Everywhere),
        ("shop.Secret", Visibility::File),
        ("shop.Registry", Visibility::Everywhere),
        ("shop.Handler", Visibility::Everywhere),
        ("shop.Names", Visibility::Everywhere),
        ("shop.Id", Visibility::Everywhere),
    ];
    assert_eq!(told(KOTLIN, "Order.kt", source), expected(&all));
    assert_eq!(told(KOTLIN, "build.gradle.kts", "class Task\n"), expected(&[("Task", Visibility::File)]));
}
