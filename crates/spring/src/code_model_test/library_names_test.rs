//! Types of a library, by the names a file gives them.

use super::{java, kotlin, parsed};
use crate::code_model::*;
use crate::library_types::call;

/// The names a library may know the type of `body`'s `HERE` by, and the steps
/// left to it.
pub(super) fn library_names(language_id: &str, source: &str, receiver: &str) -> (Vec<String>, usize) {
    let tree = if language_id == JAVA { java(source) } else { kotlin(source) };
    let byte = source.find(".HERE").unwrap();
    let found = receiver_type(language_id, &tree, source, byte, receiver).unwrap();
    (found.library_names, found.steps.len())
}

#[test]
fn a_java_type_of_a_library_is_named_in_full() {
    let source = "import java.util.*;\nimport org.slf4j.Logger;\nimport java.util.Map.Entry;\nimport static java.time.DayOfWeek.MONDAY;\nclass Shop {\n    String name; Logger log; List<Shop> shops; Entry<Long, Shop> entry; Map.Entry<Long, Shop> other;\n    java.time.LocalDate day; Shop next; Comparator<Shop> order; byte[] bytes;\n    void run() { BODY.HERE; }\n}\n";
    for (body, expected, steps) in [
        ("name", &["java.util.String", "java.lang.String"][..], 0),
        ("log", &["org.slf4j.Logger"], 0),
        ("shops", &["java.util.List<Shop>", "java.lang.List<Shop>"], 0),
        ("entry", &["java.util.Map.Entry<Long, Shop>"], 0),
        ("other", &["java.util.Map.Entry<Long, Shop>", "java.lang.Map.Entry<Long, Shop>"], 0),
        ("day", &["java.time.LocalDate"], 0),
        ("next", &[], 0),
        ("order", &["java.util.Comparator<Shop>", "java.lang.Comparator<Shop>"], 0),
        ("Logger", &["org.slf4j.Logger"], 0),
        // A constant and a nested type are looked for in the type around.
        ("MONDAY", &["java.time.DayOfWeek"], 1),
        ("Entry", &["java.util.Map"], 1),
        ("\"a \" + \"text\"", &["java.util.String", "java.lang.String"], 0),
        ("name.trim()", &["java.util.String", "java.lang.String"], 1),
    ] {
        let source = source.replace("BODY", body);
        let receiver = body.rsplit(|c: char| !c.is_alphanumeric()).next().unwrap();
        let expected = (expected.iter().map(|name| name.to_string()).collect(), steps);
        assert_eq!(library_names(JAVA, &source, receiver), expected, "{body}");
    }
}

/// A package before a type says which one it is, and an import what a function
/// that the file does not declare is a member of.
#[test]
fn a_call_is_of_what_the_file_names_or_imports() {
    let java = "import static org.mockito.Mockito.mock;\nimport static shop.Samples.*;\nimport static org.junit.Assert.*;\nclass Shop {\n    Shop own() { return this; }\n    void run() { BODY.HERE; }\n}\n";
    let kotlin = "import org.mockito.Mockito.mock\nimport java.util.*\nclass Shop {\n    val name = \"\"\n    fun run() { BODY.HERE }\n}\nfun open() { BODY.THERE }\n";
    let found = |language_id: &str, body: &str, end: &str| {
        let source = if language_id == JAVA { java } else { kotlin }.replace("BODY", body);
        let found = receiver_type(language_id, &parsed(language_id, &source), &source, source.find(end).unwrap(), "").unwrap();
        // The last of those it may be a member of.
        let found = found.each().pop().unwrap();
        (found.type_name, found.library_names, found.steps.into_iter().map(|step| step.name).collect::<Vec<_>>().join(" "))
    };
    let expected = |type_name: &str, library_names: &[&str], steps: &str| {
        (type_name.to_string(), library_names.iter().map(|name| name.to_string()).collect::<Vec<_>>(), steps.to_string())
    };

    let imported = "static shop.Samples|org.junit.Assert";
    for (body, answer) in [
        ("java.time.LocalDate.now()", expected("LocalDate", &["java.time.LocalDate"], "now")),
        ("new java.io.File(\"a\")", expected("File", &["java.io.File"], "")),
        ("mock(Shop.class)", expected("Mockito", &["org.mockito.Mockito"], "mock")),
        ("sample(1)", expected("Shop", &[imported], "sample")),
        // The file's own comes first, on the way.
        ("own()", expected("Shop", &[imported], "own")),
    ] {
        assert_eq!(found(JAVA, body, ".HERE"), answer, "{body}");
    }
    for (body, answer) in [
        // What it is given may tell its type arguments.
        ("java.io.File(\"a\")", expected("File", &["java.io.File"], "File")),
        ("mock(Shop::class.java)", expected("Mockito", &["org.mockito.Mockito"], "mock")),
        ("listOf(1)", expected("Shop", &["static java.util.*"], "listOf")),
        ("name.apply { listOf(1).first()", expected("", &["static java.util.*"], "listOf first")),
        ("(1 to 2)", expected("", &["static "], "to")),
        // What a lambda puts in tells what is made of it.
        ("buildList { add(1) }.first()", expected("Shop", &["static java.util.*"], "listOf first")),
        ("buildSet { if (name == null) add(1) }.first()", expected("Shop", &["static java.util.*"], "setOf first")),
        ("buildMap { put(1, 2) }.keys", expected("Collections", &["java.util.Collections"], "singletonMap toMap keys")),
        ("buildMap { this[1] = 2 }", expected("Collections", &["java.util.Collections"], "singletonMap toMap")),
    ] {
        assert_eq!(found(KOTLIN, body, ".HERE"), answer, "{body}");
    }
    assert_eq!(found(KOTLIN, "listOf(1)", ".THERE"), expected("", &["static java.util.*"], "listOf"));
}

#[test]
fn the_values_given_to_a_call_have_types() {
    let given = |language_id: &str, source: &str| -> Vec<String> {
        let tree = parsed(language_id, source);
        let found = receiver_type(language_id, &tree, source, source.find(".HERE").unwrap(), "").unwrap();
        let given = found.steps.last().unwrap().given.iter().map(|given| {
            let type_ = argument_type(language_id, &tree, source, given.range.clone());
            let name = type_.map_or("?".to_string(), |type_| type_.library_names.into_iter().next().unwrap_or(type_.type_name));
            if given.is_function { "->".to_string() + &name } else { name }
        });
        given.collect()
    };

    let java = "class Shop {\n    int count;\n    void run(Shop shop) { f(shop, shop.count, 1, 'a', 2.0, null, Shop.class, () -> shop, \"a\" + 1, new java.util.ArrayList<Shop>()).HERE; }\n}\n";
    // `count` is a step from `Shop`.
    let expected = ["Shop", "Shop", "int", "char", "double", "?", "java.lang.Class<Shop>", "->Shop", "java.lang.String", "java.util.ArrayList<Shop>"];
    assert_eq!(given(JAVA, java), expected);
    // Of `*all`, one of what it holds is a step away.
    let kotlin = "class Shop {\n    fun run(shop: Shop, all: Array<Shop>) { f(shop, name = shop, *all, Shop::class.java, shop to 1) { shop }.HERE }\n}\n";
    assert_eq!(given(KOTLIN, kotlin), ["Shop", "Shop", "kotlin.Array<Shop>", "java.lang.Class<Shop>", "static ", "->Shop"]);
}

#[test]
fn a_kotlin_type_of_a_library_is_one_of_kotlins_before_the_jdks() {
    let source = "import org.slf4j.Logger as Log\nimport java.time.LocalDate\nimport java.util.*\nclass Shop(val log: Log, val day: LocalDate?, val name: String, val shops: MutableList<Shop>, val tags: List<String>, val any: Any, val id: UUID) {\n    fun run() { BODY.HERE }\n}\n";
    for (body, expected) in [
        ("log", &["org.slf4j.Logger"][..]),
        ("day", &["java.time.LocalDate"]),
        ("id", &["java.util.UUID", "kotlin.UUID", "java.lang.UUID"]),
        // `java.util.*` brings no `List` to Kotlin.
        ("name", &["java.util.String", "kotlin.String", "java.lang.String"]),
        ("shops", &["java.util.MutableList<Shop>", "kotlin.MutableList<Shop>", "kotlin.collections.MutableList<Shop>", "java.lang.List<Shop>", "java.util.List<Shop>"]),
        ("tags", &["kotlin.List<String>", "kotlin.collections.List<String>", "java.lang.List<String>", "java.util.List<String>"]),
        ("any", &["java.util.Any", "kotlin.Any", "java.lang.Object"]),
    ] {
        let (mut names, steps) = library_names(KOTLIN, &source.replace("BODY", body), body);
        // Of Kotlin's packages, where the type is not.
        let others = ["kotlin.io.", "kotlin.ranges.", "kotlin.sequences.", "kotlin.text."];
        names.retain(|name| !others.iter().any(|package| name.starts_with(package)));
        names.retain(|name| !name.starts_with("kotlin.collections.") || name.contains('<'));
        assert_eq!((names, steps), (expected.iter().map(|name| name.to_string()).collect(), 0), "{body}");
    }
}

#[test]
fn every_supertype_is_told_with_its_arguments() {
    let source = "import org.data.JpaRepository;\nclass Shop extends Base<Shop> implements Runnable, a.b.Has<Shop> { interface Orders extends JpaRepository<Shop, Long> { } enum Color { RED { } } record Line(int id) { } Object o = new Base() { }; }\nclass Base<T> { }\n";
    let tree = java(source);
    let names = |type_name: &str| -> Vec<(String, Vec<String>)> {
        let supertypes = supertypes(JAVA, &tree, source, type_name).into_iter();
        supertypes.map(|supertype| (supertype.type_name, supertype.library_names)).collect()
    };
    let named = |type_name: &str, library_names: &[&str]| (type_name.to_string(), library_names.iter().map(|name| name.to_string()).collect::<Vec<_>>());
    let object = named("Object", &["java.lang.Object"]);

    assert_eq!(names("Shop"), [named("Base<Shop>", &[]), named("Runnable", &["java.lang.Runnable"]), named("Has<Shop>", &["a.b.Has<Shop>"]), object.clone()]);
    assert_eq!(names("Shop.Orders"), [named("JpaRepository<Shop, java.lang.Long>", &["org.data.JpaRepository<Shop, Long>"]), object.clone()]);
    assert_eq!(names("Shop.Color"), [named("Enum<Shop.Color>", &["java.lang.Enum<Shop.Color>"]), object.clone()]);
    assert_eq!(names("Shop.Line"), [named("Record", &["java.lang.Record"]), object.clone()]);
    assert_eq!(names(&format!("enum_constant@{}", source.find("RED").unwrap()))[0], named("Shop.Color", &[]));
    assert_eq!(names(&format!("object_creation_expression@{}", source.find("new Base").unwrap())), [named("Base", &[]), object]);
    assert!(names("Nowhere").is_empty());

    let source = "import lombok.experimental.*;\nimport java.util.List;\nclass Shop { @SuperBuilder @FieldNameConstants(asEnum = true) static class Order extends Sale<Shop> { @Delegate List<Shop> shops; } static class Sale<T> { } }\n";
    let tree = java(source);
    let seen = |type_name: &str| -> Vec<(String, MemberView)> {
        supertypes(JAVA, &tree, source, type_name).into_iter().map(|supertype| (supertype.type_name, supertype.view)).collect()
    };
    let inherited = |name: &str| (name.to_string(), MemberView::Inherited);
    assert_eq!(seen("Shop.Order"), [inherited("Shop.Sale<Shop>"), inherited("Object"), ("List<Shop>".to_string(), MemberView::Outside)]);
    assert_eq!(seen("Shop.Order.OrderBuilder"), [inherited("Shop.Sale.SaleBuilder"), inherited("Object")]);
    assert_eq!(seen("Shop.Order.Fields"), [inherited("Enum<Shop.Order.Fields>"), inherited("Object")]);

    let source = "class Shop : Base<Shop>(), Runnable\n";
    let supertypes = supertypes(KOTLIN, &kotlin(source), source, "Shop");
    assert_eq!(supertypes.iter().map(|supertype| supertype.type_name.as_str()).collect::<Vec<_>>(), ["Base<Shop>", "Runnable", "Object"]);
    let source = "enum class Color { RED }\n";
    let supertypes = crate::code_model::supertypes(KOTLIN, &kotlin(source), source, "Color");
    assert_eq!(supertypes[0].library_names, ["java.lang.Enum<Color>"]);
}

/// Its names are in full whatever the file imports.
#[test]
fn what_a_library_answers_is_read_in_the_file_it_is_about() {
    let source = "class Shop { class Order { } }\n";
    let tree = java(source);
    let read = |written: &str, view| {
        let found = written_type(JAVA, &tree, source, written, view).unwrap();
        (found.type_name, found.library_names, found.in_this_file, found.steps.len())
    };
    let stream = "java.util.stream.Stream<java.time.LocalDate>";
    assert_eq!(read(stream, MemberView::Outside), (stream.to_string(), vec![stream.to_string()], true, 0));
    assert_eq!(read("Shop.Order", MemberView::Outside), ("Shop.Order".to_string(), vec![], true, 0));
    assert_eq!(read("java.util.Map.Entry", MemberView::Static), ("Map.Entry".to_string(), vec!["java.util.Map.Entry".to_string()], false, 0));

    // And so is what the extension itself knows of such a type.
    let first = member_type(JAVA, &tree, source, stream, &call("findFirst")).unwrap();
    assert_eq!(first.type_name, "Optional<java.time.LocalDate>");
    assert_eq!(first.library_names[1], "java.util.Optional<java.time.LocalDate>");
}
