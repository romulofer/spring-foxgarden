use std::path::{Path, PathBuf};

use fg_extension::{GivenValue, ReceiverType, TypeLibrary};

use super::*;
use crate::library_types::call;
use crate::test_classes::{class, jar, jdk, kotlin_stdlib};
use crate::{JAVA, KOTLIN};

const OBJECT_CLASS: &str = "java/lang/Object
    toString ()Ljava/lang/String;
    getClass ()Ljava/lang/Class<*>;";
const STRING: &str = "java/lang/String
    length ()I
    strip ()Ljava/lang/String;";
const COLLECTION: &str = "interface java/util/Collection <E:Ljava/lang/Object;>Ljava/lang/Object;Ljava/lang/Iterable<TE;>;
    size ()I
    stream ()Ljava/util/stream/Stream<TE;>;
    toArray ()[Ljava/lang/Object;";
const LIST: &str = "interface java/util/List <E:Ljava/lang/Object;>Ljava/lang/Object;Ljava/util/Collection<TE;>;
    get (I)TE;
    remove (I)TE;";
const ARRAY_LIST: &str = "java/util/ArrayList <E:Ljava/lang/Object;>Ljava/lang/Object;Ljava/util/List<TE;>;
    size ()I
    remove (I)TE;
    trimToSize ()V
    toString ()Ljava/lang/String;
    <init> (I)V
    <init> (Ljava/util/Collection<+TE;>;)V";
const MAP: &str = "interface java/util/Map <K:Ljava/lang/Object;V:Ljava/lang/Object;>Ljava/lang/Object;
    put (TK;TV;)TV;
    putIfAbsent (TK;TV;)TV;";

fn open(dir: &Path) -> JvmLibrary {
    jdk(&dir.join("jdk"), 21, &[OBJECT_CLASS, STRING, COLLECTION, LIST, ARRAY_LIST, MAP]);
    let shop = dir.join("shop.jar");
    let classes = [
        (
            "shop/Order.class",
            class("shop/Order Ljava/lang/Object;Ljava/lang/Comparable<Lshop/Order;>;\n getTags ()Ljava/util/List<Ljava/lang/String;>;\n static NONE Lshop/Order;\n static Companion Lshop/Order$Companion;\n type Companion\n type Line"),
        ),
        ("shop/Order$Companion.class", class("shop/Order$Companion\n open ()Lshop/Order;")),
        (
            "shop/Orders.class",
            class("shop/Orders\n static open (Ljava/lang/Object;)Lshop/Order;\n static firstOf <T:Ljava/lang/Object;>(Ljava/util/List<+TT;>;)TT;\n static firstOf (I)I"),
        ),
    ];
    jar(&shop, &classes.each_ref().map(|(name, bytes)| (*name, &bytes[..])));
    JvmLibrary::open(dir, &[shop, kotlin_stdlib(dir)], || vec![dir.join("jdk")]).unwrap()
}

/// `trim(): String` for each member, those every value has left out.
fn listed(library: &JvmLibrary, type_name: &str, view: MemberView) -> Vec<String> {
    let members = library.members(KOTLIN, type_name, view).unwrap().into_iter().filter(|member| !member.is_common);
    members.map(written).collect()
}

fn written(member: TypeMember) -> String {
    let params: Vec<String> = member.params.into_iter().map(|(type_text, _)| type_text).collect();
    let params = if member.kind == MemberKind::Method { format!("({})", params.join(", ")) } else { String::new() };
    format!("{}{params}: {}", member.name, member.type_text)
}

#[test]
fn a_string_has_kotlins_members_and_the_functions_that_extend_it() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());

    // `trim` is listed once, with parameters, and not a `CharSequence`'s too.
    let expected = [
        "get(Int): Char",
        "compareTo(String): Int",
        "length: Int",
        "trim((Char) -> Boolean): String",
        "split(String..., Boolean): List<String>",
        "lastIndex: Int",
        "atLeast(String): String",
        "each(Int): String",
    ];
    // By Kotlin's name and by the JDK's.
    assert_eq!(listed(&library, "kotlin.String", MemberView::Outside), expected);
    assert_eq!(listed(&library, "java.lang.String", MemberView::Outside), expected);
    let common = library.members(KOTLIN, "kotlin.String", MemberView::Outside).unwrap().into_iter().filter(|member| member.is_common);
    assert_eq!(
        common.map(written).collect::<Vec<_>>(),
        ["toString(): String", "equals(Any?): Boolean", "hash(): Int", "let((String) -> R): R", "to(B): Map.Entry<String, B>"]
    );
    assert_eq!(listed(&library, "kotlin.String", MemberView::Static), ["format(String, Any?...): String"]);
    assert_eq!(listed(&library, "kotlin.Int", MemberView::Static), ["MAX_VALUE: Int"]);
    assert!(library.members(KOTLIN, "kotlin.Nowhere", MemberView::Outside).is_none());
    assert!(library.has_type("kotlin.collections.List<Order>") && !library.has_type("kotlin.Nowhere"));
}

#[test]
fn a_collection_has_the_functions_its_values_allow() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());
    let common = [
        "filter((Order) -> Boolean): List<Order>",
        "map((Order) -> R): List<R>",
        "filterNotNull(): List<Order>",
        // Of a type of the project's it is not known.
        "sorted(): List<Order>",
    ];

    let of_orders = listed(&library, "kotlin.collections.List<Order>", MemberView::Outside);
    assert_eq!(of_orders[..5], ["get(Int): Order", "size: Int", "stream(): Stream<Order>", "iterator(): Iterator<Order>", "firstOrNull(): Order?"]);
    assert_eq!(of_orders[5..9], common);
    assert_eq!(of_orders[9..], ["onEach((Order) -> Unit): List<Order>"]);
    // Java's can be changed.
    assert_eq!(listed(&library, "java.util.List<Order>", MemberView::Outside)[..2], ["removeAt(Int): Order", "add(Order): Boolean"]);

    let has = |type_name: &str, member: &str| listed(&library, type_name, MemberView::Outside).iter().any(|listed| listed == member);
    assert!(has("kotlin.collections.List<kotlin.Int>", "sum(): Int") && has("java.util.List<java.lang.Integer>", "sum(): Int"));
    assert!(!has("kotlin.collections.List<kotlin.String>", "sum(): Int") && !has("kotlin.collections.List<?>", "sum(): Int"));
    assert!(!has("kotlin.collections.List<kotlin.Int?>", "sum(): Int"));
    assert!(has("kotlin.collections.List<java.util.List<Order>>", "flatten(): List<Order>"));
    assert!(has("kotlin.collections.List<shop.Order>", "sorted(): List<Order>"));
    assert!(!has("kotlin.collections.List<kotlin.collections.List<Order>>", "sorted(): List<List<Order>>"));
    assert!(has("kotlin.collections.List<Order?>", "filterNotNull(): List<Order>"));
    assert!(has("kotlin.collections.List<out Order>", "get(Int): Order"));
    assert!(has("kotlin.collections.MutableMap<Long, Order>", "putIfAbsent(Long, Order): Order?"));
}

#[test]
fn a_class_of_the_jdk_has_kotlins_names_for_what_it_inherits() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());

    let of_list = listed(&library, "java.util.ArrayList<Order>", MemberView::Outside);
    assert_eq!(of_list[..4], ["trimToSize(): ", "removeAt(Int): Order", "add(Order): Boolean", "get(Int): Order"]);
    for java in ["size(", "remove(", "toArray(", "toString("] {
        assert!(!of_list.iter().any(|member| member.starts_with(java)), "{java} in {of_list:?}");
    }
    let of_order = listed(&library, "shop.Order", MemberView::Outside);
    assert_eq!(of_order, ["tags: List<String>", "compareTo(Order): Int", "atLeast(Order): Order"]);
    assert_eq!(listed(&library, "shop.Order", MemberView::Static)[..3], ["open(): Order", "Companion: class", "Line: class"]);
    // `super.` has no functions that extend it.
    assert_eq!(listed(&library, "shop.Order", MemberView::Inherited)[2..], of_order[..2]);
}

#[test]
fn a_chain_goes_through_kotlins_types_and_functions() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());
    let of = |type_name: &str, name: &str, arguments: Option<usize>, returns: Option<&str>| {
        let returns = returns.map(|type_name| {
            Box::new(ReceiverType {
                type_name: type_name.to_string(),
                source_name: String::new(),
                view: MemberView::Outside,
                in_this_file: false,
                library_names: Vec::new(),
                steps: Vec::new(),
                is_the_receivers: false, otherwise: None,
            })
        });
        let step = MemberStep { arguments, returns, ..call(name) };
        library.member_type(KOTLIN, type_name, &step).map(|(written, _)| written)
    };

    for (type_name, name, arguments, returns, expected) in [
        ("kotlin.String", "length", None, None, Some("kotlin.Int")),
        ("kotlin.String", "length", Some(0), None, None),
        ("java.lang.String", "trim", Some(0), None, Some("kotlin.String")),
        ("kotlin.CharSequence", "trim", Some(0), None, Some("kotlin.CharSequence")),
        ("kotlin.String", "split", Some(1), None, Some("kotlin.collections.List<kotlin.String>")),
        ("kotlin.String", "split", Some(4), None, Some("kotlin.collections.List<kotlin.String>")),
        // Deprecated, but it can still be called.
        ("kotlin.String", "toUpperCase", Some(0), None, Some("kotlin.String")),
        ("kotlin.String", "gone", Some(0), None, None),
        ("kotlin.String", "each", Some(1), None, Some("kotlin.String")),
        ("kotlin.String", "format", Some(3), None, Some("kotlin.String")),
        ("kotlin.Int", "MAX_VALUE", None, None, Some("kotlin.Int")),
        ("kotlin.collections.List<Order>", "firstOrNull", Some(0), None, Some("Order")),
        ("kotlin.collections.List<Order>", "map", Some(1), Some("Customer"), Some("kotlin.collections.List<Customer>")),
        ("kotlin.collections.List<Order>", "map", Some(1), None, Some("kotlin.collections.List<?>")),
        ("kotlin.collections.List<Order>", "component1", Some(0), None, Some("Order")),
        ("kotlin.collections.List<Order>", "stream", Some(0), None, Some("java.util.stream.Stream<Order>")),
        ("kotlin.collections.List<Order>", "toArray", Some(0), None, None),
        ("java.util.ArrayList<Order>", "size", None, None, Some("kotlin.Int")),
        ("kotlin.collections.Map<Long, Order>", "entries", None, None, Some("kotlin.collections.Set<kotlin.collections.Map.Entry<Long, Order>>")),
        ("kotlin.collections.Map", "Entry", None, None, Some("kotlin.collections.Map.Entry")),
        ("Order", "let", Some(1), Some("Customer"), None),
        ("java.lang.Object", "let", Some(1), Some("Customer"), Some("Customer")),
        ("shop.Order", "tags", None, None, Some("kotlin.collections.MutableList<kotlin.String>")),
        ("shop.Order", "open", Some(0), None, Some("shop.Order")),
        ("shop.Order", "Line", None, None, Some("shop.Order.Line")),
    ] {
        assert_eq!(of(type_name, name, arguments, returns).as_deref(), expected, "{type_name} {name}");
    }
}

#[test]
fn a_call_gives_what_the_values_it_is_given_tell() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());
    let given = |name: &str, given: &[&str]| {
        let given = given.iter().map(|written| GivenValue {
            range: 0..0,
            name: None,
            is_function: written.starts_with("->"),
            type_: Some(ReceiverType {
                type_name: written.trim_start_matches("->").to_string(),
                source_name: String::new(),
                view: MemberView::Outside,
                in_this_file: false,
                library_names: Vec::new(),
                steps: Vec::new(),
                is_the_receivers: false, otherwise: None,
            }),
        });
        MemberStep { arguments: Some(given.len()), given: given.collect(), ..call(name) }
    };

    for (type_name, step, expected) in [
        ("static ", given("listOf", &["Order"]), Some("kotlin.collections.List<Order>")),
        ("static ", given("listOf", &["Order", "Order"]), Some("kotlin.collections.List<Order>")),
        // Unlike Java's, an array is one value.
        ("static ", given("listOf", &["kotlin.Array<Order>"]), Some("kotlin.collections.List<kotlin.Array<Order>>")),
        ("static ", given("held", &["->Order"]), Some("Order")),
        // `order to 1`, `Order` being the project's.
        ("static ", given("to", &["Order", "kotlin.Int"]), Some("kotlin.collections.Map.Entry<Order, kotlin.Int>")),
        ("static ", given("gone", &[]), None),
        ("static ", given("printed", &["Order"]), None),
        ("static ", given("trim", &["kotlin.String"]), None),
        ("static shop.Orders", given("open", &["Order"]), Some("shop.Order")),
        // Java's `List` is given one that cannot be changed.
        ("shop.Orders", given("firstOf", &["kotlin.collections.List<Order>"]), Some("Order")),
        ("shop.Orders", given("firstOf", &["java.util.ArrayList<Order>"]), Some("Order")),
        ("kotlin.String", given("atLeast", &["kotlin.String"]), Some("kotlin.String")),
    ] {
        assert_eq!(library.member_type(KOTLIN, type_name, &step).map(|(written, _)| written).as_deref(), expected, "{type_name} {step:?}");
    }
    assert!(library.depends_on_arguments(KOTLIN, "static ", &given("listOf", &["Order"])));
    assert!(library.depends_on_arguments(KOTLIN, "shop.Orders", &given("firstOf", &["Order"])));
    assert!(!library.depends_on_arguments(KOTLIN, "static ", &given("gone", &["Order"])));
    // `ArrayList(orders)`
    let created = MemberStep { kind: StepKind::Creation, ..given("ArrayList", &["kotlin.collections.List<Order>"]) };
    assert!(library.depends_on_arguments(KOTLIN, "java.util.ArrayList", &created));
    let told = library.member_type(KOTLIN, "java.util.ArrayList", &created);
    assert_eq!(told, Some(("java.util.ArrayList<Order>".to_string(), MemberView::Outside)));
    // To Java there are only the ones its file imports.
    assert!(library.member_type(JAVA, "static ", &given("listOf", &["Order"])).is_none());
}

/// The project's types have those functions too, but only the project knows
/// which type it is.
#[test]
fn what_every_value_has_is_told_for_any_type() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());

    let members = library.members(KOTLIN, "java.lang.Object", MemberView::Outside).unwrap();
    assert!(members.iter().all(|member| member.is_common));
    let members: Vec<String> = members.into_iter().map(written).collect();
    assert_eq!(members, ["equals(Any?): Boolean", "toString(): String", "hash(): Int", "let((T) -> R): R", "to(B): Map.Entry<A, B>"]);
}

/// What a Kotlin source of the project calls `String` is Java's to a Java file.
#[test]
fn java_sees_the_jdks_type_behind_kotlins() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());

    let members = library.members(JAVA, "kotlin.String", MemberView::Outside).unwrap().into_iter();
    assert_eq!(members.filter(|member| !member.is_common).map(written).collect::<Vec<_>>(), ["length(): int", "strip(): String"]);
    let strip = library.member_type(JAVA, "kotlin.String", &call("strip")).unwrap();
    assert_eq!(strip.0, "java.lang.String");
    let first = library.member_type(JAVA, "kotlin.collections.List<Order>", &MemberStep { arguments: Some(1), ..call("get") });
    assert_eq!(first.unwrap().0, "Order");
}

/// Set `FOXGARDEN_JDK` to a JDK 9 or later and `FOXGARDEN_KOTLIN_STDLIB` to a
/// `kotlin-stdlib` jar.
#[test]
#[ignore = "needs a real JDK and Kotlin's standard library"]
fn the_real_standard_library_tells_its_types_members() {
    let path = |name: &str| PathBuf::from(std::env::var_os(name).expect(name));
    let library = JvmLibrary::open(Path::new(""), &[path("FOXGARDEN_KOTLIN_STDLIB")], || vec![path("FOXGARDEN_JDK")]).unwrap();

    for (type_name, members) in [
        (
            "kotlin.String",
            &["length: Int", "isNotBlank(): Boolean", "uppercase(Locale): String", "toIntOrNull(Int): Int?", "lines(): List<String>"][..],
        ),
        (
            "kotlin.collections.List<Order>",
            &["filter((Order) -> Boolean): List<Order>", "map((Order) -> R): List<R>", "groupBy((Order) -> K): Map<K, List<Order>>", "lastIndex: Int"],
        ),
        ("java.util.ArrayList<kotlin.Int>", &["size: Int", "sum(): Int", "ensureCapacity(Int): ", "sortBy((Int) -> R?): "]),
        ("java.io.File", &["readText(Charset): String", "name: String"]),
        ("kotlin.IntArray", &["average(): Double", "size: Int"]),
        ("java.lang.IllegalStateException", &["message: String?", "stackTraceToString(): String"]),
    ] {
        let listed = listed(&library, type_name, MemberView::Outside);
        for member in members {
            assert!(listed.iter().any(|listed| listed == member), "{member} of {type_name} in {listed:#?}");
        }
        assert!(!listed.iter().any(|listed| listed.starts_with("sumBy") || listed.starts_with("toUpperCase")), "{type_name}");
    }
    let value = |type_name: &str| GivenValue {
        range: 0..0,
        is_function: false,
        name: None,
        type_: Some(ReceiverType {
            type_name: type_name.to_string(),
            source_name: String::new(),
            view: MemberView::Outside,
            in_this_file: false,
            library_names: Vec::new(),
            steps: Vec::new(),
            is_the_receivers: false, otherwise: None,
        }),
    };
    let given = vec![value("shop.Order"), value("kotlin.Int")];
    let created = MemberStep { kind: StepKind::Creation, arguments: Some(2), given, ..call("Pair") };
    let told = library.member_type(KOTLIN, "kotlin.Pair", &created).map(|(written, _)| written);
    assert_eq!(told.as_deref(), Some("kotlin.Pair<shop.Order, kotlin.Int>"));
    let of_lambda = |name: &str, before: &[&str], index: usize, count: usize| {
        let mut given: Vec<GivenValue> = before.iter().map(|type_name| value(type_name)).collect();
        given.push(GivenValue { range: 0..0, is_function: true, name: None, type_: None });
        let parameter = fg_extension::LambdaParameter { function: before.len(), index, count, otherwise: None };
        MemberStep { arguments: Some(given.len()), given, kind: StepKind::LambdaParameter(parameter), ..call(name) }
    };
    const LIST: &str = "kotlin.collections.List<Order>";
    const MAP: &str = "kotlin.collections.Map<kotlin.Long, Order>";
    for (type_name, step, expected) in [
        (LIST, of_lambda("map", &[], 0, 1), "Order"),
        (LIST, of_lambda("forEach", &[], 0, 1), "Order"),
        (LIST, of_lambda("forEachIndexed", &[], 0, 2), "kotlin.Int"),
        (LIST, of_lambda("forEachIndexed", &[], 1, 2), "Order"),
        (LIST, of_lambda("fold", &["Total"], 0, 2), "Total"),
        (LIST, of_lambda("fold", &["Total"], 1, 2), "Order"),
        (LIST, of_lambda("chunked", &["kotlin.Int"], 0, 1), "kotlin.collections.List<Order>"),
        (LIST, of_lambda("sortedBy", &[], 0, 1), "Order"),
        (LIST, of_lambda("sumOf", &[], 0, 1), "Order"),
        (LIST, of_lambda("groupBy", &[], 0, 1), "Order"),
        (LIST, of_lambda("getOrElse", &["kotlin.Int"], 0, 1), "kotlin.Int"),
        (MAP, of_lambda("map", &[], 0, 1), "kotlin.collections.Map.Entry<kotlin.Long, Order>"),
        (MAP, of_lambda("forEach", &[], 0, 1), "kotlin.collections.Map.Entry<kotlin.Long, Order>"),
        (MAP, of_lambda("forEach", &[], 1, 2), "Order"),
        (MAP, of_lambda("filterKeys", &[], 0, 1), "kotlin.Long"),
        (MAP, of_lambda("mapValues", &[], 0, 1), "kotlin.collections.Map.Entry<kotlin.Long, Order>"),
        ("kotlin.sequences.Sequence<Order>", of_lambda("filter", &[], 0, 1), "Order"),
        ("kotlin.String", of_lambda("filter", &[], 0, 1), "kotlin.Char"),
        ("static ", of_lambda("compareBy", &[], 0, 1), ""),
    ] {
        let told = library.member_type(KOTLIN, type_name, &step).map(|(written, _)| written).unwrap_or_default();
        assert_eq!(told, expected, "{type_name} {}", step.name);
    }
    let of_receiver = |name: &str, before: &[&str], type_arguments: &[&str]| MemberStep {
        kind: StepKind::LambdaReceiver { function: before.len() },
        type_arguments: type_arguments.iter().map(|name| name.to_string()).collect(),
        ..of_lambda(name, before, 0, 1)
    };
    for (type_name, step, expected) in [
        ("static ", of_receiver("buildString", &[], &[]), "java.lang.StringBuilder"),
        ("static ", of_receiver("buildString", &["kotlin.Int"], &[]), "java.lang.StringBuilder"),
        ("static ", of_receiver("buildList", &[], &["Order"]), "kotlin.collections.MutableList<Order>"),
        ("static ", of_receiver("with", &["Order"], &[]), "Order"),
        (LIST, of_receiver("apply", &[], &[]), LIST),
        (LIST, of_receiver("map", &[], &[]), ""),
        (LIST, of_receiver("also", &[], &[]), ""),
        ("static ", of_receiver("lazy", &[], &[]), ""),
    ] {
        let told = library.member_type(KOTLIN, type_name, &step).map(|(written, _)| written).unwrap_or_default();
        assert_eq!(told, expected, "{type_name} {}", step.name);
    }
    // Of what is not `this`, none is given to it.
    assert_eq!(library.member_type(KOTLIN, "static ", &of_lambda("buildString", &[], 0, 1)), None);
}

#[test]
fn every_overload_of_a_function_is_told() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());
    let told = |type_name: &str, view: MemberView, name: &str| -> Vec<String> {
        let overloads = library.overloads(KOTLIN, type_name, view, name).into_iter();
        let types = |member: &TypeMember| member.params.iter().map(|(type_, _)| type_.clone()).collect::<Vec<_>>().join(", ");
        overloads.map(|member| format!("{}({})", member.name, types(&member))).collect()
    };
    assert_eq!(told("kotlin.String", MemberView::Outside, "trim"), ["trim()", "trim((Char) -> Boolean)"]);
    assert_eq!(told("kotlin.collections.List<shop.Order>", MemberView::Outside, "filter"), ["filter((Order) -> Boolean)"]);
    // The JDK's method, which Kotlin's type has too.
    let map = "kotlin.collections.MutableMap<kotlin.Int, kotlin.Long>";
    assert_eq!(told(map, MemberView::Outside, "putIfAbsent"), ["putIfAbsent(Int, Long)"]);
    assert_eq!(told("shop.Orders", MemberView::Static, "firstOf"), ["firstOf(List<out T>)", "firstOf(Int)"]);
    assert_eq!(told("shop.Order", MemberView::Static, "open"), ["open()"], "of the companion");
    // What a file calls by name alone.
    assert_eq!(told("static ", MemberView::Inside, "listOf"), ["listOf(T)", "listOf(T...)"]);
}
