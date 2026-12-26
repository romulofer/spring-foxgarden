use std::path::{Path, PathBuf};

use fg_extension::{GivenValue, ReceiverType, TypeLibrary};

use super::*;
use crate::library_types::call;
use crate::test_classes::{class, jar, jdk, kotlin_class, kotlin_file, kotlin_module, kotlin_stdlib};
use crate::{JAVA, KOTLIN};
use crate::lambda_names::lambda_names_test::as_written;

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

    // `trim()` and `trim { }`, and not a `CharSequence`'s too.
    let expected = [
        "get(Int): Char",
        "compareTo(String): Int",
        "length: Int",
        "trim(): String",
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
                is_the_receivers: false, otherwise: None, excluded: Vec::new(),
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
        let given = given.iter().map(|written| GivenValue { supertypes: Vec::new(),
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
                is_the_receivers: false, otherwise: None, excluded: Vec::new(),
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
        // Declared with the types that have no class file.
        ("static ", given("arrayOf", &["Order"]), Some("kotlin.Array<Order>")),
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
    let value = |type_name: &str| GivenValue { supertypes: Vec::new(),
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
            is_the_receivers: false, otherwise: None, excluded: Vec::new(),
        }),
    };
    let given = vec![value("shop.Order"), value("kotlin.Int")];
    let created = MemberStep { kind: StepKind::Creation, arguments: Some(2), given, ..call("Pair") };
    let told = library.member_type(KOTLIN, "kotlin.Pair", &created).map(|(written, _)| written);
    assert_eq!(told.as_deref(), Some("kotlin.Pair<shop.Order, kotlin.Int>"));
    let of_lambda = |name: &str, before: &[&str], index: usize, count: usize| {
        let mut given: Vec<GivenValue> = before.iter().map(|type_name| value(type_name)).collect();
        given.push(GivenValue { supertypes: Vec::new(), range: 0..0, is_function: true, name: None, type_: None });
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
        // An interface made from a lambda.
        ("java.util.Comparator<Order>", of_lambda("<init>", &[], 0, 2), "Order"),
        ("java.util.Comparator<Order>", of_lambda("<init>", &[], 0, 1), ""),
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

/// A library of Kotlin's that extends the types of `open`: a page and what
/// writes one.
fn with_pages(dir: &Path) -> JvmLibrary {
    jdk(&dir.join("jdk"), 21, &[OBJECT_CLASS, STRING, COLLECTION, LIST, ARRAY_LIST, MAP]);
    let pages = dir.join("pages.jar");
    let modules = [kotlin_module(&["web/PagesKt", "web/internal/PartsKt", "web/api/NoneKt"]), kotlin_module(&["web/PagesKt", "web/api/PagesKt"])];
    let functions = "fun web.Page.change(kotlin.Function1<this web.PageDsl<kotlin.Int>, kotlin.Unit>): web.Page
        fun web.Page.old(): kotlin.Int
        fun <T> kotlin.collections.List<T>.table(kotlin.Function2<this web.Page, T, kotlin.Unit>): web.Table<T>
        fun <T> kotlin.collections.List<T>.numbered(kotlin.Int, kotlin.Function3<this web.Page, at: kotlin.Int, T, kotlin.Unit>): kotlin.Unit
        fun <T> kotlin.collections.List<T>.later(suspend kotlin.Function3<at: kotlin.Int, T, kotlin.coroutines.Continuation<in kotlin.Unit>, kotlin.Any?>): kotlin.Unit
        fun <T> T.shown(): T
        val kotlin.CharSequence.title: web.Page
        fun page(suspend kotlin.Function2<this web.PageDsl<kotlin.String>, kotlin.coroutines.Continuation<in kotlin.Unit>, kotlin.Any?>): web.Page
        fun Page(kotlin.String): web.Page
        fun Text(kotlin.String): kotlin.Unit
        fun pageOf(): web.Page
        fun pageOf(vararg kotlin.String): web.Page";
    let classes = [
        ("META-INF/web.kotlin_module", modules[0].clone()),
        ("META-INF/api.kotlin_module", modules[1].clone()),
        ("web/PagesKt.class", kotlin_file("web/PagesKt", functions, &[("old", "(Lweb/Page;)I", false)])),
        ("web/internal/PartsKt.class", kotlin_file("web/internal/PartsKt", "fun pageParts(): web.Page", &[])),
        (
            "web/api/PagesKt.class",
            kotlin_file("web/api/PagesKt", "fun web.Page.change(kotlin.String): kotlin.String\nfun pageOf(kotlin.Int): kotlin.String", &[]),
        ),
        ("web/Table.class", kotlin_class("web/Table", "class web.Table<T>\nval rows: kotlin.collections.List<T>")),
        (
            "web/PageDsl.class",
            kotlin_class(
                "web/PageDsl",
                "class web.PageDsl<T> : web.Block<T>
                fun head(kotlin.String =, kotlin.Function1<this web.Table<T>, kotlin.Unit>): kotlin.Unit
                fun kotlin.String.inside(): kotlin.Int
                var lang: kotlin.String?",
            ),
        ),
        (
            "web/Screen.class",
            kotlin_class(
                "web/Screen",
                "class web.Screen
                constructor(kotlin.String =, kotlin.Function1<this web.PageDsl<kotlin.Int>, kotlin.Unit>)
                constructor(kotlin.Int)",
            ),
        ),
        ("web/Cell.class", kotlin_class("web/Cell", "class web.Cell<T>\nconstructor(T, kotlin.Function2<this web.Table<T>, T, kotlin.Unit>)")),
        ("web/Block.class", kotlin_class("web/Block", "class web.Block<B>\nfun last(): B")),
        // Java's.
        ("web/Page.class", class("web/Page\n getUrl ()Ljava/lang/String;")),
    ];
    jar(&pages, &classes.each_ref().map(|(name, bytes)| (*name, &bytes[..])));
    JvmLibrary::open(dir, &[pages, kotlin_stdlib(dir)], || vec![dir.join("jdk")]).unwrap()
}

#[test]
fn a_type_has_the_functions_of_libraries_to_import() {
    let dir = tempfile::tempdir().unwrap();
    let library = with_pages(dir.path());
    let extending = |type_name: &str, name: Option<&str>| -> Vec<String> {
        let found = library.extending(KOTLIN, type_name, name).into_iter();
        found.map(|free| format!("{} {}{}", free.qualified_name, if free.member.is_common { "common " } else { "" }, written(free.member))).collect()
    };

    const ALL: &str = "web.shown common shown(): Page";
    assert_eq!(
        extending("web.Page", None),
        ["web.change change(PageDsl<Int>.() -> Unit): Page", "web.api.change change(String): String", ALL]
    );
    assert_eq!(extending("web.Page", Some("shown")), [ALL]);
    assert_eq!(extending("kotlin.String", Some("title")), ["web.title title: Page"]);
    assert_eq!(extending("java.util.ArrayList<Order>", Some("table")), ["web.table table(Page.(Order) -> Unit): Table<Order>"]);
    assert_eq!(extending("web.Nowhere", None), [""; 0]);
    assert!(library.extending(JAVA, "web.Page", None).is_empty());
    assert!(library.extending(KOTLIN, "static web.*", None).is_empty());
    let given = |type_name: &str, name: &str| library.extending(KOTLIN, type_name, Some(name))[0].member.lambda.is_some();
    assert!(given("web.Page", "change") && given("java.util.ArrayList<Order>", "table") && !given("web.Page", "shown"));
    let lambda = |name: &str| as_written(&library.extending(KOTLIN, "java.util.ArrayList<Order>", Some(name))[0].member.lambda);
    assert_eq!((lambda("numbered"), lambda("later")), ("() { at, order -> }".to_string(), "{ at, order -> }".to_string()));
    // What has a default need not be given.
    let of_dsl = library.members(KOTLIN, "web.PageDsl<kotlin.Int>", MemberView::Outside).unwrap();
    let given: Vec<String> = of_dsl.into_iter().filter(|member| member.lambda.is_some() && !member.is_common).map(|member| member.name).collect();
    assert_eq!(given, ["head"]);
    // They are not the type's own.
    let listed = listed(&library, "web.Page", MemberView::Outside);
    assert_eq!(listed, ["url: String"]);
}

/// What `step` leads to in a call given one function as its last value.
fn with_lambda(name: &str, kind: StepKind) -> MemberStep {
    let given = vec![GivenValue { supertypes: Vec::new(), range: 0..0, is_function: true, name: None, type_: None }];
    MemberStep { arguments: Some(1), given, kind, ..call(name) }
}

fn property(name: &str) -> MemberStep {
    MemberStep { arguments: None, ..call(name) }
}

fn lambda_parameter(index: usize, count: usize) -> StepKind {
    StepKind::LambdaParameter(fg_extension::LambdaParameter { function: 0, index, count, otherwise: None })
}

#[test]
fn a_chain_goes_through_the_functions_of_libraries() {
    let dir = tempfile::tempdir().unwrap();
    let library = with_pages(dir.path());
    let receiver = |name: &str| with_lambda(name, StepKind::LambdaReceiver { function: 0 });
    for (type_name, step, expected) in [
        ("web.Page", receiver("web.change"), Some("web.PageDsl<kotlin.Int>")),
        ("web.Page", receiver("web.api.change"), None),
        ("web.Page", MemberStep { arguments: Some(1), ..call("web.change") }, Some("web.Page")),
        ("web.Page", MemberStep { arguments: Some(1), ..call("web.api.change") }, Some("kotlin.String")),
        // By its name alone it is not known which one it is.
        ("web.Page", MemberStep { arguments: Some(1), ..call("change") }, None),
        ("web.Page", MemberStep { arguments: Some(0), ..call("web.shown") }, Some("web.Page")),
        ("kotlin.String", property("web.title"), Some("web.Page")),
        ("kotlin.collections.List<Order>", receiver("web.table"), Some("web.Page")),
        ("kotlin.collections.List<Order>", with_lambda("web.table", lambda_parameter(0, 1)), Some("Order")),
        ("kotlin.collections.List<Order>", with_lambda("web.table", StepKind::Member), Some("web.Table<Order>")),
        // Kotlin's own view of a class tells what `this` is, and the class file
        // of none here has a member.
        ("web.PageDsl<kotlin.Int>", receiver("head"), Some("web.Table<kotlin.Int>")),
        ("web.PageDsl<kotlin.Int>", property("lang"), Some("kotlin.String")),
        ("web.PageDsl<kotlin.Int>", MemberStep { arguments: Some(0), ..call("last") }, Some("kotlin.Int")),
        ("web.Table<Order>", property("rows"), Some("kotlin.collections.List<Order>")),
        // What a file calls on nothing, by what it imports.
        ("static web.page", receiver("page"), Some("web.PageDsl<kotlin.String>")),
        ("static web.*", MemberStep { arguments: Some(1), ..call("page") }, Some("web.Page")),
        ("static web.api.*", receiver("page"), None),
        ("static ", receiver("page"), None),
        ("static web.*|web.api.pageOf", MemberStep { arguments: Some(0), ..call("pageOf") }, Some("web.Page")),
        ("static web.api.pageOf", MemberStep { arguments: Some(1), ..call("pageOf") }, Some("kotlin.String")),
    ] {
        let told = library.member_type(KOTLIN, type_name, &step).map(|(written, _)| written);
        assert_eq!(told.as_deref(), expected, "{type_name} {}", step.name);
    }
}

/// What the class file alone does not tell: `this`, and what has a default.
#[test]
fn a_constructor_of_a_kotlin_library_says_what_this_is_in_a_lambda() {
    let dir = tempfile::tempdir().unwrap();
    let library = with_pages(dir.path());
    let of_type = |type_name: &str| ReceiverType {
        type_name: type_name.to_string(),
        source_name: String::new(),
        view: MemberView::Outside,
        in_this_file: false,
        library_names: Vec::new(),
        steps: Vec::new(),
        is_the_receivers: false,
        otherwise: None,
        excluded: Vec::new(),
    };
    let created = |name: &str, given: &[Option<&str>], kind: StepKind| {
        let given = given.iter().map(|type_| GivenValue { supertypes: Vec::new(), range: 0..0, is_function: type_.is_none(), name: None, type_: type_.map(of_type) });
        MemberStep { arguments: Some(given.len()), given: given.collect(), kind, ..call(name) }
    };
    let receiver = |function: usize| StepKind::LambdaReceiver { function };
    for (type_name, step, expected) in [
        ("web.Screen", created("<init>", &[None], receiver(0)), Some("web.PageDsl<kotlin.Int>")),
        ("web.Screen", created("<init>", &[Some("kotlin.String"), None], receiver(1)), Some("web.PageDsl<kotlin.Int>")),
        ("web.Cell", created("<init>", &[Some("kotlin.String"), None], receiver(1)), Some("web.Table<kotlin.String>")),
        ("web.Cell", created("Cell", &[Some("kotlin.String"), None], StepKind::Creation), Some("web.Cell<kotlin.String>")),
        ("web.Screen", created("<init>", &[None, None, None], receiver(0)), None),
    ] {
        let told = library.member_type(KOTLIN, type_name, &step).map(|(written, _)| written);
        assert_eq!(told.as_deref(), expected, "{type_name} {step:?}");
    }
}

#[test]
fn a_class_of_a_kotlin_library_has_what_kotlin_sees_in_it() {
    let dir = tempfile::tempdir().unwrap();
    let library = with_pages(dir.path());

    // `inside` is for a `String` where `this` is a `PageDsl`.
    let of_this = |type_name: &str, name: Option<&str>| -> Vec<String> {
        let found = library.member_extensions(KOTLIN, "web.PageDsl<kotlin.Int>", type_name, name).into_iter();
        found.map(|free| format!("{} {}", free.qualified_name, written(free.member))).collect()
    };
    assert_eq!(of_this("kotlin.String", None), ["web.PageDsl<kotlin.Int>.inside inside(): Int"]);
    assert_eq!(of_this("kotlin.String", Some("outside")), [""; 0]);
    assert_eq!(of_this("web.Page", None), [""; 0]);
    let inside = MemberStep { arguments: Some(0), ..call("web.PageDsl<kotlin.Int>.inside") };
    let told = library.member_type(KOTLIN, "kotlin.String", &inside).map(|(written, _)| written);
    assert_eq!(told.as_deref(), Some("kotlin.Int"));

    let expected = ["head(String, Table<Int>.() -> Unit): ", "lang: String?", "last(): Int"];
    assert_eq!(listed(&library, "web.PageDsl<kotlin.Int>", MemberView::Outside), expected);
    let named = |type_name: &str, view: MemberView, name: &str| -> Vec<String> {
        library.overloads(KOTLIN, type_name, view, name).into_iter().map(written).collect()
    };
    assert_eq!(named("web.PageDsl<kotlin.Int>", MemberView::Outside, "head"), expected[..1]);
    assert_eq!(named("static web.*", MemberView::Inside, "pageOf"), ["pageOf(): Page", "pageOf(String...): Page"]);
    assert_eq!(named("static web.api.pageOf", MemberView::Inside, "pageOf"), ["pageOf(Int): String"]);
}

#[test]
fn a_word_may_name_a_function_of_a_library() {
    let dir = tempfile::tempdir().unwrap();
    let library = with_pages(dir.path());
    let names = |typed: &str| -> Vec<(String, MemberKind)> {
        library.names(KOTLIN, typed, 30).into_iter().map(|free| (free.qualified_name, free.member.kind)).collect()
    };
    let function = |name: &str| (name.to_string(), MemberKind::Method);

    // Nothing of what the library keeps to itself, nor what extends a type.
    assert_eq!(names("pag"), ["web.page", "web.api.pageOf", "web.pageOf"].map(function));
    assert_eq!(names("chan"), []);
    // The function called like a type is not offered besides it.
    let types: Vec<_> = names("Pag").into_iter().filter(|(name, _)| name == "web.Page").collect();
    assert_eq!(types, [("web.Page".to_string(), MemberKind::Type)]);
    assert_eq!(names("Tex"), [function("web.Text")]);
    assert!(library.names(JAVA, "page", 30).is_empty());
}

/// With `FOXGARDEN_JDK` a JDK's home and `FOXGARDEN_JARS` jars joined by `:`,
/// `kotlin-stdlib`, `spring-security-config`, `spring-web`,
/// `spring-data-commons`, `spring-boot` and `kotlinx-coroutines-core-jvm` among
/// them.
#[test]
#[ignore = "needs real libraries"]
fn real_libraries_tell_their_functions() {
    let home = PathBuf::from(std::env::var("FOXGARDEN_JDK").expect("FOXGARDEN_JDK"));
    let jars: Vec<PathBuf> = std::env::var("FOXGARDEN_JARS").expect("FOXGARDEN_JARS").split(':').map(PathBuf::from).collect();
    let library = JvmLibrary::open(Path::new(""), &jars, || vec![home.clone()]).unwrap();
    const HTTP: &str = "org.springframework.security.config.annotation.web.builders.HttpSecurity";
    const DSL: &str = "org.springframework.security.config.annotation.web.HttpSecurityDsl";
    const RESPONSE: &str = "org.springframework.web.client.RestClient.ResponseSpec";
    const FLOW: &str = "kotlinx.coroutines.flow.Flow<Order>";
    const SCOPE: &str = "kotlinx.coroutines.CoroutineScope";
    let receiver = |name: &str| with_lambda(name, StepKind::LambdaReceiver { function: 0 });
    let given = |name: &str, count: usize| MemberStep { arguments: Some(count), ..call(name) };
    let typed = |name: &str| MemberStep { type_arguments: vec!["Order".to_string()], ..given(name, 0) };
    for (type_name, step, expected) in [
        (HTTP, receiver("org.springframework.security.config.annotation.web.invoke"), DSL),
        (DSL, receiver("csrf"), "org.springframework.security.config.annotation.web.CsrfDsl"),
        (DSL, receiver("authorizeHttpRequests"), "org.springframework.security.config.annotation.web.AuthorizeHttpRequestsDsl"),
        (RESPONSE, typed("org.springframework.web.client.body"), "Order"),
        ("org.springframework.data.repository.CrudRepository<Order, kotlin.Long>", given("org.springframework.data.repository.findByIdOrNull", 1), "Order"),
        (SCOPE, receiver("kotlinx.coroutines.launch"), SCOPE),
        (SCOPE, with_lambda("kotlinx.coroutines.launch", StepKind::Member), "kotlinx.coroutines.Job"),
        (FLOW, with_lambda("kotlinx.coroutines.flow.map", lambda_parameter(0, 1)), "Order"),
        (FLOW, given("kotlinx.coroutines.flow.toList", 0), "kotlin.collections.List<Order>"),
        ("static kotlinx.coroutines.*", receiver("runBlocking"), SCOPE),
        ("static org.springframework.boot.runApplication", typed("runApplication"), "org.springframework.context.ConfigurableApplicationContext"),
        // One with `reified` types, which Java cannot call.
        ("kotlin.collections.List<kotlin.Any>", typed("filterIsInstance"), "kotlin.collections.List<Order>"),
    ] {
        let told = library.member_type(KOTLIN, type_name, &step).map(|(written, _)| written);
        assert_eq!(told.as_deref(), Some(expected), "{type_name} {}", step.name);
    }
    const SPEC: &str = "java.util.concurrent.ExecutorService";
    for (type_name, given, not_given) in [
        (HTTP, &["csrf", "authorizeHttpRequests", "sessionManagement"][..], &["build", "getSharedObject"][..]),
        (DSL, &["csrf", "authorizeHttpRequests"], &["securityMatcher"]),
        (SPEC, &["submit", "execute"], &["shutdown", "invokeAll"]),
        ("kotlin.collections.List<kotlin.String>", &["filter", "map", "forEach", "sumOf", "first"], &["fold", "contains", "take", "plus"]),
    ] {
        let members = library.members(KOTLIN, type_name, MemberView::Outside).unwrap();
        let takes_lambda = |name: &str| {
            members.iter().any(|member| member.name == name && member.lambda.as_ref().is_some_and(|lambda| !lambda.after_others))
        };
        assert!(given.iter().all(|name| takes_lambda(name)), "{type_name}");
        assert!(!not_given.iter().any(|name| takes_lambda(name)), "{type_name}");
    }
    for (type_name, name, expected) in [
        ("kotlin.collections.List<kotlin.String>", "fold", "() { acc, s -> }"),
        ("kotlin.collections.List<shop.Order>", "forEachIndexed", "{ index, order -> }"),
        ("kotlin.collections.List<shop.Order>", "reduce", "{ acc, order -> }"),
        ("kotlin.collections.List<shop.Order>", "windowed", "() { }"),
        ("kotlin.collections.MutableMap<kotlin.String, shop.Order>", "forEach", "{ s, order -> }"),
        ("kotlin.collections.MutableMap<kotlin.String, shop.Order>", "getOrPut", "() { }"),
        ("kotlin.collections.MutableMap<kotlin.String, shop.Order>", "merge", "() { order1, order2 -> }"),
        ("java.util.concurrent.CompletableFuture<shop.Order>", "thenApply", "{ }"),
    ] {
        let members = library.members(KOTLIN, type_name, MemberView::Outside).unwrap();
        let given: Vec<String> = members.iter().filter(|member| member.name == name).map(|member| as_written(&member.lambda)).collect();
        assert!(given.iter().any(|given| given == expected), "{type_name} {name}: {given:?}");
    }
    // What only a `RouterFunctionDsl` has for a string.
    const ROUTER: &str = "org.springframework.web.servlet.function.RouterFunctionDsl";
    let nest = library.member_extensions(KOTLIN, ROUTER, "kotlin.String", Some("nest"));
    assert_eq!(nest.iter().map(|free| as_written(&free.member.lambda)).collect::<Vec<_>>(), ["{ }"]);
    let told = library.member_type(KOTLIN, "kotlin.String", &receiver(&nest[0].qualified_name)).map(|(written, _)| written);
    assert_eq!(told.as_deref(), Some(ROUTER));
    // A constructor's own `this`, and a companion that has a name.
    let of_recursion = library.member_type(KOTLIN, "kotlin.DeepRecursiveFunction<kotlin.Int, kotlin.Long>", &with_lambda("<init>", StepKind::LambdaReceiver { function: 0 }));
    assert!(of_recursion.as_ref().is_some_and(|(written, _)| written.starts_with("kotlin.DeepRecursiveScope<")), "{of_recursion:?}");
    let random = library.members(KOTLIN, "kotlin.random.Random", MemberView::Static).unwrap();
    assert!(random.iter().any(|member| member.name == "nextInt"));
    let collect = library.members(KOTLIN, FLOW, MemberView::Outside).unwrap();
    let collect: Vec<String> = collect.iter().filter(|member| member.name == "collect").map(|member| as_written(&member.lambda)).collect();
    assert_eq!(collect, ["{ }"], "`FlowCollector` is a `fun interface` that suspends");
    let launch = library.extending(KOTLIN, SCOPE, Some("launch"));
    assert!(launch.iter().any(|free| as_written(&free.member.lambda) == "{ }"), "its context and its start have defaults");
    for (typed, expected) in [("runA", "org.springframework.boot.runApplication"), ("runB", "kotlinx.coroutines.runBlocking"), ("measureTimeM", "kotlin.system.measureTimeMillis")] {
        let names = library.names(KOTLIN, typed, 30);
        assert!(names.iter().any(|free| free.qualified_name == expected), "{typed}: {names:?}");
    }
}

/// What a function of Kotlin's or a type made from a lambda gives it where the
/// call is written with its type arguments. With `FOXGARDEN_JDK` a JDK's home
/// and `FOXGARDEN_KOTLIN_STDLIB` the jar of `kotlin-stdlib`.
#[test]
#[ignore = "needs real libraries"]
fn a_lambda_given_to_a_call_with_type_arguments_is_told() {
    let home = PathBuf::from(std::env::var("FOXGARDEN_JDK").expect("FOXGARDEN_JDK"));
    let jar = PathBuf::from(std::env::var("FOXGARDEN_KOTLIN_STDLIB").expect("FOXGARDEN_KOTLIN_STDLIB"));
    let library = JvmLibrary::open(Path::new(""), &[jar], || vec![home.clone()]).unwrap();
    for body in [
        "val by = Comparator<Order> { a, b -> a.x }",
        // As it is read while the name is still to be typed.
        "val by = Comparator<Order> { a, b -> a.}",
        "val by = compareBy<Order> { it.x }",
        "val by = compareBy<Order> { it.}",
        "orders.sortedWith(compareBy<Order> { it.x })",
        "val all = PriorityQueue<Order> { a, b -> a.x }",
        "val all = PriorityQueue<Order>(1) { a, b -> a.x }",
        "val all = java.util.PriorityQueue<Order> { a, b -> a.x }",
        "val all = java.util.PriorityQueue<Order>(1) { a, b -> a.}",
        "val all = object : PriorityQueue<Order>({ a, b -> a.x }) { }",
    ] {
        let source = format!("package shop\n\nimport java.util.PriorityQueue\n\nclass Till(val orders: List<Order>) {{\n    fun run() {{\n        {body}\n    }}\n}}\n");
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&crate::kotlin_grammar::LANGUAGE.into()).expect("a bundled grammar must load");
        let tree = parser.parse(&source, None).expect("parse");
        let dot = ["it.", " a."].iter().find_map(|value| Some(source.find(value)? + value.len() - 1)).unwrap();
        let found = crate::code_model::receiver_type(KOTLIN, &tree, &source, dot, "").expect(body);
        let told = found.each().into_iter().find_map(|found| {
            let name = found.library_names.iter().find(|name| library.has_type(name))?;
            library.member_type(KOTLIN, name, &found.steps[0]).map(|(told, _)| told)
        });
        assert_eq!(told.as_deref(), Some("Order"), "{body}");
    }
}
