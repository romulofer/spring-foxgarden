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
        ("com.example.shop.Order.Line", Visibility::Everywhere),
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
fn a_java_files_static_methods_are_told_after_its_types() {
    let source = "package shop;
public class Mappers {
    static { load(1); }
    private static final Map<String, Order> ALL = of(1);
    public static OrderDto toDto(Order order) {
        return Other.of(order);
    }
    public static OrderDto toDto(Order order, int depth) { return null; }
    static void helper() {}
    private static void hidden() {}
    public void own() {}
    @Bean
    public static <T> List<T> all() {}
    public static <T> List<T> all(
        Class<T> of) {}
    public static void main(String[] args) {}
    public interface Named { static Named of(String name) { return null; } }
    private static class Secret { public static void a() {} }
}
";
    let told: Vec<String> = declared_types(JAVA, Path::new("Mappers.java"), source)
        .into_iter()
        .filter(|free| free.member.kind == MemberKind::Method)
        .map(|free| {
            let names: Vec<&str> = free.member.params.iter().map(|(_, name)| name.as_str()).collect();
            format!("{} {}({}) of {} {:?}", free.member.type_text, free.qualified_name, names.join(", "), free.holder.unwrap(), free.visibility)
        })
        .collect();
    assert_eq!(told, [
        "OrderDto shop.Mappers.toDto(order) of shop.Mappers Everywhere",
        "void shop.Mappers.helper() of shop.Mappers Package",
        "List<T> shop.Mappers.all(of) of shop.Mappers Everywhere",
    ]);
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
        // Of `create`, `made` and `type`.
        ("shop.Shop", Visibility::OtherLanguages),
    ];
    assert_eq!(told(KOTLIN, "Order.kt", source), expected(&all));
    assert_eq!(told(KOTLIN, "build.gradle.kts", "class Task\n"), expected(&[("Task", Visibility::File)]));
}

#[test]
fn functions_outside_of_a_type_are_a_class_to_other_languages() {
    let declared = |path: &str, source: &str| {
        let types = declared_types(KOTLIN, Path::new(path), source).into_iter();
        types.map(|type_| (type_.qualified_name, type_.visibility)).collect::<Vec<_>>()
    };
    let source = "package shop\nclass Order\nfun Order.toDto() = 1\n";
    let expected = [("shop.Order".to_string(), Visibility::Everywhere), ("shop.MappersKt".to_string(), Visibility::OtherLanguages)];
    assert_eq!(declared("Mappers.kt", source), expected);
    assert_eq!(declared("build.gradle.kts", "fun a() = 1\n"), []);
    assert_eq!(declared("Mappers.kt", "object Mapping {\n    fun Order.toDto() = 1\n}\n").len(), 1);
}

#[test]
fn a_type_declared_in_another_is_told_with_that_ones_name() {
    let java = "package shop;
public class Order
        extends Base {
    private int id;
    public static class Line {}
    public enum Status { OPEN }
    static class Helper {
        public interface Rule {}
        protected static class Hidden { }
    }
    private static class Secret {
        public static class Inner {}
    }
    void run() {
        class Local {}
    }
    public record Pair(int a) {}
}
interface Shop {
    class Till {}
}
";
    let all = [
        ("shop.Order", Visibility::Everywhere),
        ("shop.Order.Line", Visibility::Everywhere),
        ("shop.Order.Status", Visibility::Everywhere),
        ("shop.Order.Helper", Visibility::Package),
        ("shop.Order.Helper.Rule", Visibility::Package),
        ("shop.Order.Helper.Hidden", Visibility::File),
        ("shop.Order.Secret", Visibility::File),
        ("shop.Order.Secret.Inner", Visibility::File),
        ("shop.Order.Pair", Visibility::Everywhere),
        ("shop.Shop", Visibility::Package),
        ("shop.Shop.Till", Visibility::Package),
    ];
    assert_eq!(told(JAVA, "Order.java", java), expected(&all));

    let kotlin = "package shop

data class Order(
    val id: Long,
) : Base() {
    enum class Status { OPEN }
    companion object {
        class Made
    }
}
sealed interface Event {
    data class Created(val id: Long) : Event
    data object Gone : Event
}
";
    let all = [
        ("shop.Order", Visibility::Everywhere),
        ("shop.Order.Status", Visibility::Everywhere),
        ("shop.Event", Visibility::Everywhere),
        ("shop.Event.Created", Visibility::Everywhere),
        ("shop.Event.Gone", Visibility::Everywhere),
    ];
    assert_eq!(told(KOTLIN, "Order.kt", kotlin), expected(&all));
}

#[test]
fn a_comment_or_a_long_string_starts_only_outside_of_what_a_slash_slash_leaves_out() {
    assert_eq!(opening("int a; /* b"), Some(("*/", 9)));
    assert_eq!(opening("String s = \"\"\"a"), Some(("\"\"\"", 14)));
    assert_eq!(opening("a / b; // /* c"), None);
    assert_eq!(opening("\"a\" + \"\" // \"\"\""), None);
    assert_eq!(opening("//*"), None);
    assert_eq!(opening("/*// \"\"\""), Some(("*/", 2)));
}
