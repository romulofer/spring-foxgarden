use fg_extension::{MemberStep, MemberView, ReceiverType, TypeMember};
use tree_sitter::Tree;

use crate::across_languages::{member_type, type_members};
use crate::code_model::{receiver_type, supertypes};
use crate::library_types::call;
use crate::{JAVA, KOTLIN};

fn parse(language_id: &str, source: &str) -> Tree {
    let mut parser = tree_sitter::Parser::new();
    let language = if language_id == JAVA { tree_sitter_java::LANGUAGE } else { tree_sitter_kotlin_ng::LANGUAGE };
    parser.set_language(&language.into()).unwrap();
    parser.parse(source, None).unwrap()
}

const JAVA_BOX: &str = "package shop.api;
import java.util.List;
import com.other.Order;
class Box<T, K extends Key> extends Base<T> implements Named<List<T>> {
    private T value;
    K key;
    List<T> all;
    T[] some;
    T getValue() { return value; }
    void put(K key, List<? extends T> values) { }
    Box<T, K> self() { return this; }
    static <T> Box<T, ?> of(T value) { return null; }
}
";

const KOTLIN_BOX: &str = "package shop.api
class Box<T, K : Key>(val value: T, var key: K) : Base<T>(), Named<List<T>> {
    val all: List<T>? = null
    val first = all.first()
    fun put(key: K, vararg values: T): T? = null
    fun self(): Box<T, K> = this
}
";

fn shown(members: &[TypeMember], name: &str) -> String {
    let member = members.iter().find(|member| member.name == name).unwrap_or_else(|| panic!("no {name} in {members:?}"));
    let params: Vec<String> = member.params.iter().map(|(type_, name)| format!("{type_} {name}")).collect();
    format!("({}) {}", params.join(", "), member.type_text)
}

fn step(name: &str, arguments: Option<usize>) -> MemberStep {
    MemberStep { arguments, ..call(name) }
}

/// The type of the variable `x` in `source`.
fn type_of_x(language_id: &str, source: &str) -> ReceiverType {
    let tree = parse(language_id, source);
    receiver_type(language_id, &tree, source, source.find("x.y").unwrap() + 1, "x").unwrap()
}

#[test]
fn a_type_is_named_with_its_arguments_as_any_file_can_read_them() {
    let imports = "package shop;\nimport java.time.LocalDate;\nimport java.util.*;\nimport com.api.Outer.Dto;\n";
    for (written, expected) in [
        ("Box<Dto, LocalDate>", "Box<com.api.Outer.Dto, java.time.LocalDate>"),
        ("Box<Line, Till>", "Box<shop.Till.Line, shop.Till>"),
        ("Box<String, Long>", "Box<java.lang.String, java.lang.Long>"),
        ("Box<List<Dto>, Map<String, Line[]>>", "Box<java.util.List<com.api.Outer.Dto>, java.util.Map<java.lang.String, shop.Till.Line[]>>"),
        ("Box<? extends Dto, ?>", "Box<com.api.Outer.Dto, ?>"),
        ("Box<Neighbor, com.b.Far>", "Box<Neighbor, com.b.Far>"),
        ("Box<?, ?>", "Box"),
        ("Box", "Box"),
    ] {
        let source = format!("{imports}class Till {{ static class Line {{ }} void run({written} x) {{ x.y; }} }}\n");
        let found = type_of_x(JAVA, &source);
        assert_eq!((found.type_name.as_str(), found.source_name.as_str()), (expected, "Box"), "{written}");
    }
    for (written, expected) in [
        ("Box<Dto, Int>", "Box<com.api.Outer.Dto, kotlin.Int>"),
        ("Box<Line?, String>", "Box<shop.Line, kotlin.String>"),
        ("Box<List<Dto>, MutableList<Any>>", "Box<kotlin.collections.List<com.api.Outer.Dto>, kotlin.collections.MutableList<kotlin.Any>>"),
        ("Box<out Dto, *>", "Box<com.api.Outer.Dto, ?>"),
        ("Box<(Dto) -> Int, Dto>", "Box<?, com.api.Outer.Dto>"),
    ] {
        let source = format!("package shop\nimport com.api.Outer.Dto\nclass Line\nfun run(x: {written}) {{ x.y }}\n");
        assert_eq!(type_of_x(KOTLIN, &source).type_name, expected, "{written}");
    }
}

#[test]
fn arguments_that_grow_without_end_are_dropped() {
    let written = "Order, ".repeat(200) + "Order";
    assert_eq!(type_of_x(JAVA, &format!("class Till {{ void run(Box<{written}> x) {{ x.y; }} }}\n")).type_name, "Box");
}

#[test]
fn members_are_listed_with_the_arguments_in_place_of_the_parameters() {
    let given = "Box<com.shop.Order, java.lang.Long>";
    let tree = parse(JAVA, JAVA_BOX);
    let of = |reader: &str, view| type_members(reader, JAVA, &tree, JAVA_BOX, given, view);
    let own = of(JAVA, MemberView::Inside);
    assert_eq!(shown(&own, "value"), "() Order");
    assert_eq!(shown(&own, "key"), "() Long");
    assert_eq!(shown(&own, "all"), "() List<Order>");
    assert_eq!(shown(&own, "some"), "() Order[]");
    assert_eq!(shown(&own, "put"), "(Long key, List<? extends Order> values) void");
    let of_kotlin = of(KOTLIN, MemberView::Outside);
    assert_eq!(shown(&of_kotlin, "value"), "() Order");
    assert_eq!(shown(&of_kotlin, "put"), "(Long key, List<out Order> values) ");

    let given = "Box<java.util.List<com.shop.Order>, java.lang.Integer>";
    let tree = parse(KOTLIN, KOTLIN_BOX);
    let of = |reader: &str| type_members(reader, KOTLIN, &tree, KOTLIN_BOX, given, MemberView::Outside);
    assert_eq!(shown(&of(KOTLIN), "key"), "() Int");
    assert_eq!(shown(&of(KOTLIN), "put"), "(Int key, List<Order>... values) List<Order>?");
    assert_eq!(shown(&of(JAVA), "getKey"), "() Integer");
    assert_eq!(shown(&of(JAVA), "getValue"), "() List<Order>");

    // Without them it reads as declared.
    let own = type_members(KOTLIN, KOTLIN, &tree, KOTLIN_BOX, "Box", MemberView::Inside);
    assert_eq!(shown(&own, "value"), "() T");
}

#[test]
fn a_members_type_follows_the_arguments() {
    let told = |reader: &str, language_id: &str, source: &str, type_name: &str, step: MemberStep| {
        let tree = parse(language_id, source);
        member_type(reader, language_id, &tree, source, type_name, &step).map(|found| found.type_name).unwrap_or_default()
    };
    let given = "Box<com.shop.Outer.Order, java.lang.Long>";
    let java = |step| told(JAVA, JAVA, JAVA_BOX, given, step);
    // Not the `Order` that the box's own file imports.
    assert_eq!(java(step("value", None)), "Outer.Order");
    assert_eq!(java(step("getValue", Some(0))), "Outer.Order");
    assert_eq!(java(step("all", None)), "List<com.shop.Outer.Order>");
    assert_eq!(java(step("some", None)), "Array<com.shop.Outer.Order>");
    assert_eq!(java(step("key", None)), "Long");
    assert_eq!(java(step("self", Some(0))), "Box<com.shop.Outer.Order, java.lang.Long>");
    assert_eq!(told(KOTLIN, JAVA, JAVA_BOX, given, step("value", None)), "Outer.Order");
    assert_eq!(told(JAVA, JAVA, JAVA_BOX, "Box", step("key", None)), "Key", "its bound");

    let given = "Box<com.shop.Order, kotlin.Int>";
    let kotlin = |step| told(KOTLIN, KOTLIN, KOTLIN_BOX, given, step);
    assert_eq!(kotlin(step("value", None)), "Order");
    assert_eq!(kotlin(step("all", None)), "List<com.shop.Order>");
    assert_eq!(kotlin(step("put", Some(2))), "Order");
    assert_eq!(told(JAVA, KOTLIN, KOTLIN_BOX, given, step("getValue", Some(0))), "Order");
    assert_eq!(told(KOTLIN, KOTLIN, KOTLIN_BOX, "Box", step("key", None)), "Key");
    // A Java type given Kotlin's `Int`.
    let tree = parse(JAVA, JAVA_BOX);
    let key = member_type(KOTLIN, JAVA, &tree, JAVA_BOX, given, &step("key", None)).unwrap();
    assert_eq!(key.library_names, ["java.lang.Integer"]);
}

/// `val first = all.first()`: the way to its type starts at `this`.
#[test]
fn a_member_told_by_its_value_keeps_the_arguments() {
    let tree = parse(KOTLIN, KOTLIN_BOX);
    let found = member_type(KOTLIN, KOTLIN, &tree, KOTLIN_BOX, "Box<com.shop.Order, ?>", &step("first", None)).unwrap();
    let steps: Vec<&str> = found.steps.iter().map(|step| step.name.as_str()).collect();
    assert_eq!((found.type_name.as_str(), &steps[..]), ("List<com.shop.Order>", &["first"][..]));

    let source = "class Page<T>(val items: List<T>) {\n    fun top() = items.first()\n    fun same() = this.next\n}\n";
    let tree = parse(KOTLIN, source);
    let found = member_type(KOTLIN, KOTLIN, &tree, source, "Page<shop.Order>", &step("same", Some(0))).unwrap();
    assert_eq!((found.type_name.as_str(), found.steps.len()), ("Page<shop.Order>", 1));
}

#[test]
fn a_supertype_is_given_the_arguments_of_the_type() {
    let names = |language_id: &str, source: &str, type_name: &str| -> Vec<String> {
        let tree = parse(language_id, source);
        supertypes(language_id, &tree, source, type_name).into_iter().map(|supertype| supertype.type_name).collect()
    };
    let expected = ["Base<com.shop.Order>", "Named<java.util.List<com.shop.Order>>", "Object"];
    assert_eq!(names(JAVA, JAVA_BOX, "Box<com.shop.Order, java.lang.Long>"), expected);
    let expected = ["Base<com.shop.Order>", "Named<kotlin.collections.List<com.shop.Order>>", "Object"];
    assert_eq!(names(KOTLIN, KOTLIN_BOX, "Box<com.shop.Order, kotlin.Long>"), expected);
}

#[test]
fn a_variable_of_a_type_parameter_has_the_members_of_its_bound() {
    let found = |language_id: &str, source: &str| type_of_x(language_id, source).type_name;
    assert_eq!(found(JAVA, "class Till<T extends Order> { void run(T x) { x.y; } }\n"), "Order");
    assert_eq!(found(JAVA, "class Till<T extends Order> { <T extends Line & Named> void run(T x) { x.y; } }\n"), "Line");
    assert_eq!(found(JAVA, "class Till<T> { void run(T x) { x.y; } }\n"), "T");
    assert_eq!(found(KOTLIN, "class Till<T : Order> {\n    fun run(x: T?) { x.y }\n}\n"), "Order");
    assert_eq!(found(KOTLIN, "fun <reified T : Order> run(x: T) { x.y }\n"), "Order");
}

/// A builder has the parameters of the type Lombok makes it for.
#[test]
fn what_lombok_adds_is_given_the_arguments_too() {
    let source = "import lombok.*;\n@Data @Builder class Box<T> { private T value; }\n";
    let tree = parse(JAVA, source);
    let members = type_members(JAVA, JAVA, &tree, source, "Box<com.shop.Order>", MemberView::Outside);
    assert_eq!(shown(&members, "getValue"), "() Order");
    assert_eq!(shown(&members, "setValue"), "(Order value) void");
    let built = member_type(JAVA, JAVA, &tree, source, "Box.BoxBuilder<com.shop.Order>", &step("build", Some(0))).unwrap();
    assert_eq!(built.type_name, "Box<com.shop.Order>");
}
