use super::*;
use crate::JAVA;
use crate::library_types::call;
use crate::test_classes::{class, jar, jdk};
use crate::lambda_names::lambda_names_test::as_written;

use crate::class_file::{Member, PROTECTED};
use crate::jvm_library::types::is_written;

const OBJECT_CLASS: &str = "java/lang/Object
    equals (Ljava/lang/Object;)Z
    toString ()Ljava/lang/String;
    getClass ()Ljava/lang/Class<*>;
    private registerNatives ()V";
const STRING: &str = "java/lang/String
    static CASE_ORDER Ljava/util/Comparator<Ljava/lang/String;>;
    private value [B
    trim ()Ljava/lang/String;
    toString ()Ljava/lang/String;
    split (Ljava/lang/String;)[Ljava/lang/String;
    split (Ljava/lang/String;I)[Ljava/lang/String;
    static varargs format (Ljava/lang/String;[Ljava/lang/Object;)Ljava/lang/String;
    synthetic compareTo (Ljava/lang/Object;)I
    compareTo (Ljava/lang/String;)I";
const COLLECTION: &str = "interface java/util/Collection <E:Ljava/lang/Object;>Ljava/lang/Object;Ljava/lang/Iterable<TE;>;
    size ()I
    stream ()Ljava/util/stream/Stream<TE;>;
    static ofNone ()I";
const LIST: &str = "interface java/util/List <E:Ljava/lang/Object;>Ljava/lang/Object;Ljava/util/Collection<TE;>;
    size ()I
    get (I)TE;
    remove (I)TE;
    remove (Ljava/lang/Object;)Z
    static varargs of <E:Ljava/lang/Object;>([TE;)Ljava/util/List<TE;>;";
const STREAM: &str = "interface java/util/stream/Stream <T:Ljava/lang/Object;>Ljava/lang/Object;
    map <R:Ljava/lang/Object;>(Ljava/util/function/Function<-TT;+TR;>;)Ljava/util/stream/Stream<TR;>;
    flatMap <R:Ljava/lang/Object;>(Ljava/util/function/Function<-TT;+Ljava/util/stream/Stream<+TR;>;>;)Ljava/util/stream/Stream<TR;>;
    reduceTo <R:Ljava/lang/Object;>(Ljava/util/function/Function<-TT;+TR;>;)TR;
    as <R:Ljava/lang/String;>()TR;";
const MAP: &str = "interface java/util/Map <K:Ljava/lang/Object;V:Ljava/lang/Object;>Ljava/lang/Object;
    entrySet ()Ljava/util/Set<Ljava/util/Map$Entry<TK;TV;>;>;
    type Entry";
const ENTRY: &str = "interface java/util/Map$Entry <K:Ljava/lang/Object;V:Ljava/lang/Object;>Ljava/lang/Object;
    getKey ()TK;";

/// A project whose JDK is a made up one.
struct Project {
    dir: tempfile::TempDir,
    jars: Vec<PathBuf>,
}

impl Project {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        jdk(&dir.path().join("jdk"), 21, &[OBJECT_CLASS, STRING, COLLECTION, LIST, STREAM, MAP, ENTRY]);
        Self { dir, jars: Vec::new() }
    }

    fn with_jar(mut self, classes: &[(&str, &str)]) -> Self {
        let path = self.dir.path().join(format!("{}.jar", self.jars.len()));
        let classes: Vec<(String, Vec<u8>)> = classes.iter().map(|(name, java)| (format!("{name}.class"), class(java))).collect();
        jar(&path, &classes.iter().map(|(name, bytes)| (name.as_str(), &bytes[..])).collect::<Vec<_>>());
        self.jars.push(path);
        self
    }

    fn library(&self) -> JvmLibrary {
        JvmLibrary::open(self.dir.path(), &self.jars, || vec![self.dir.path().join("jdk")]).unwrap()
    }
}

/// `trim(): String` for each member.
fn listed(library: &JvmLibrary, language_id: &str, type_name: &str, view: MemberView) -> Vec<String> {
    let members = library.members(language_id, type_name, view).unwrap();
    let written = |member: TypeMember| {
        let params: Vec<String> = member.params.into_iter().map(|(type_text, _)| type_text).collect();
        let params = if member.kind == MemberKind::Method { format!("({})", params.join(", ")) } else { String::new() };
        format!("{}{params}: {}{}", member.name, member.type_text, if member.is_common { ", common" } else { "" })
    };
    members.into_iter().map(written).collect()
}

#[test]
fn a_value_has_its_types_members_and_what_every_object_has() {
    let library = Project::new().library();

    // Of two that would read the same, one is listed, with its parameters.
    assert_eq!(
        listed(&library, JAVA, "java.lang.String", MemberView::Outside),
        [
            "trim(): String",
            "toString(): String, common",
            "split(String): String[]",
            "compareTo(String): int",
            "equals(Object): boolean, common",
            "getClass(): Class<?>, common",
        ]
    );
    assert_eq!(
        listed(&library, JAVA, "java.util.List<Order>", MemberView::Outside),
        [
            "size(): int",
            "get(int): Order",
            "remove(int): Order",
            "remove(Object): boolean",
            "stream(): Stream<Order>",
            "equals(Object): boolean, common",
            "toString(): String, common",
            "getClass(): Class<?>, common",
        ]
    );
    assert!(library.members(JAVA, "java.util.Set<Order>", MemberView::Outside).is_none());
}

#[test]
fn a_types_name_has_its_static_members_and_nested_types() {
    let library = Project::new().library();

    assert_eq!(
        listed(&library, JAVA, "java.lang.String", MemberView::Static),
        ["CASE_ORDER: Comparator<String>", "format(String, Object[]): String"]
    );
    assert_eq!(listed(&library, JAVA, "java.util.Map", MemberView::Static), ["Entry: class"]);
    assert_eq!(listed(&library, JAVA, "java.util.List", MemberView::Static), ["of(E[]): List<E>"], "not `ofNone`");
}

#[test]
fn a_members_type_has_the_types_arguments_in_it() {
    let library = Project::new().library();
    let of = |type_name: &str, name: &str, arguments: Option<usize>, returns: Option<&str>| {
        let returns = returns.map(|type_name| {
            Box::new(fg_extension::ReceiverType {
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
        library.member_type(JAVA, type_name, &step).map(|(written, _)| written)
    };

    for (type_name, name, arguments, returns, expected) in [
        ("java.lang.String", "trim", Some(0), None, Some("java.lang.String")),
        ("java.lang.String", "split", Some(2), None, Some("java.lang.String[]")),
        ("java.lang.String", "format", Some(4), None, Some("java.lang.String")),
        ("java.lang.String", "trim", Some(1), None, None),
        ("java.lang.String", "trim", None, None, None),
        ("java.lang.String", "CASE_ORDER", None, None, Some("java.util.Comparator<java.lang.String>")),
        ("java.util.List<Order>", "get", Some(1), None, Some("Order")),
        ("java.util.List<? extends Order>", "stream", Some(0), None, Some("java.util.stream.Stream<Order>")),
        ("java.util.List", "get", Some(1), None, Some("java.lang.Object")),
        // `remove(int)` and `remove(Object)` differ.
        ("java.util.List<Order>", "remove", Some(1), None, None),
        ("java.util.List<Order>", "toString", Some(0), None, Some("java.lang.String")),
        ("java.util.Map<Long, List<Order>>", "entrySet", Some(0), None, Some("java.util.Set<java.util.Map.Entry<Long, List<Order>>>")),
        ("java.util.Map.Entry<Long, Order>", "getKey", Some(0), None, Some("Long")),
        ("java.util.Map", "Entry", None, None, Some("java.util.Map.Entry")),
        ("java.util.stream.Stream<Order>", "map", Some(1), Some("Customer"), Some("java.util.stream.Stream<Customer>")),
        ("java.util.stream.Stream<Order>", "map", Some(1), None, Some("java.util.stream.Stream<?>")),
        ("java.util.stream.Stream<Order>", "flatMap", Some(1), Some("Stream<Line>"), Some("java.util.stream.Stream<Line>")),
        ("java.util.stream.Stream<Order>", "reduceTo", Some(1), Some("Total"), Some("Total")),
        ("java.util.stream.Stream<Order>", "reduceTo", Some(1), None, None),
        ("java.util.stream.Stream<Order>", "as", Some(0), None, Some("java.lang.String")),
    ] {
        assert_eq!(of(type_name, name, arguments, returns).as_deref(), expected, "{type_name} {name}");
    }
}

/// The step `name`, given values of the types `given`: a function's after `->`.
fn given(name: &str, given: &[&str]) -> MemberStep {
    let given = given.iter().map(|written| fg_extension::GivenValue { supertypes: Vec::new(),
        range: 0..0,
        name: None,
        is_function: written.starts_with("->"),
        type_: Some(fg_extension::ReceiverType {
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
}

#[test]
fn a_call_gives_what_the_values_it_is_given_tell() {
    let project = Project::new().with_jar(&[
        (
            "org/data/Checks",
            "org/data/Checks
            static that <T:Ljava/lang/Object;>(TT;)Lorg/data/Check<*>;
            static that <T:Ljava/lang/Object;>(Ljava/util/List<TT;>;)Lorg/data/ListCheck<TT;>;
            static made <T:Ljava/lang/Object;>(Lorg/data/Maker<+TT;>;)TT;
            static first <T:Ljava/lang/Object;>(Ljava/util/Collection<+TT;>;)TT;",
        ),
        ("org/data/Maker", "interface org/data/Maker <T:Ljava/lang/Object;>Ljava/lang/Object;\n name ()I\n abstract make ()TT;"),
        ("org/data/Check", "org/data/Check <S:Lorg/data/Check<TS;>;>Ljava/lang/Object;\n isSet ()TS;"),
        ("org/data/ListCheck", "org/data/ListCheck <T:Ljava/lang/Object;>Lorg/data/Check<Lorg/data/ListCheck<TT;>;>;"),
    ]);
    let library = project.library();
    let of = |type_name: &str, step: &MemberStep| library.member_type(JAVA, type_name, step).map(|(written, _)| written);

    for (type_name, step, expected) in [
        ("java.util.List", given("of", &["Order"]), Some("java.util.List<Order>")),
        ("java.util.List", given("of", &["Order", "Order"]), Some("java.util.List<Order>")),
        ("java.util.List<Order>", given("remove", &["int"]), Some("Order")),
        ("java.util.List<Order>", given("remove", &["Order"]), Some("boolean")),
        ("org.data.Checks", given("that", &["java.util.List<Order>"]), Some("org.data.ListCheck<Order>")),
        ("org.data.Checks", given("that", &["Order"]), Some("org.data.Check<?>")),
        ("org.data.Checks", given("made", &["->Order"]), Some("Order")),
        ("org.data.Checks", given("first", &["java.util.List<Order>"]), Some("Order")),
        // What gives itself does so any number of times.
        ("org.data.Check<?>", call("isSet"), Some("org.data.Check<?>")),
        ("org.data.ListCheck<Order>", call("isSet"), Some("org.data.ListCheck<Order>")),
        // The functions a file imports.
        ("static org.data.Nowhere|org.data.Checks", given("made", &["->Order"]), Some("Order")),
        ("static org.data.Checks", given("nothing", &["Order"]), None),
    ] {
        assert_eq!(of(type_name, &step).as_deref(), expected, "{type_name} {step:?}");
    }

    assert!(library.depends_on_arguments(JAVA, "java.util.List", &given("of", &["Order"])));
    assert!(library.depends_on_arguments(JAVA, "static org.data.Checks", &given("that", &["Order"])));
    assert!(!library.depends_on_arguments(JAVA, "java.util.List<Order>", &given("get", &["int"])));
    assert!(!library.depends_on_arguments(JAVA, "java.util.List<Order>", &given("nothing", &["int"])));
    assert!(library.has_type("static org.data.Checks"));
}

/// `new ArrayList<>(orders)`, and a call written with its type arguments.
#[test]
fn what_is_created_has_the_type_arguments_of_what_it_is_given() {
    let project = Project::new().with_jar(&[
        (
            "org/data/Held",
            "org/data/Held <T:Ljava/lang/Object;>Ljava/lang/Object;
            <init> (TT;)V
            <init> (I)V
            <init> (Ljava/util/Collection<+TT;>;)V
            varargs <init> (TT;Ljava/lang/String;[TT;)V
            static empty <E:Ljava/lang/Object;>()Lorg/data/Held<TE;>;",
        ),
        ("org/data/Plain", "org/data/Plain\n <init> (I)V"),
    ]);
    let library = project.library();
    let created = |language_id: &str, type_name: &str, values: &[&str]| {
        let step = MemberStep { kind: StepKind::Creation, ..given("Held", values) };
        assert_eq!(library.depends_on_arguments(language_id, type_name, &step), type_name == "org.data.Held");
        library.member_type(language_id, type_name, &step)
    };
    for (values, expected) in [
        (&["Order"][..], "org.data.Held<Order>"),
        (&["java.util.List<Order>"], "org.data.Held<Order>"),
        (&["int"], "org.data.Held<?>"),
        (&["Order", "java.lang.String", "Order", "Order"], "org.data.Held<Order>"),
    ] {
        assert_eq!(created(JAVA, "org.data.Held", values), Some((expected.to_string(), MemberView::Outside)), "{values:?}");
    }
    assert_eq!(created(JAVA, "org.data.Plain", &["int"]), None);

    let step = |type_arguments: &[&str]| MemberStep {
        type_arguments: type_arguments.iter().map(|argument| argument.to_string()).collect(),
        ..call("empty")
    };
    let told = |step: &MemberStep| library.member_type(JAVA, "org.data.Held", step).map(|(written, _)| written);
    assert_eq!(told(&step(&["shop.Order"])).as_deref(), Some("org.data.Held<shop.Order>"));
    assert_eq!(told(&step(&[])).as_deref(), Some("org.data.Held<?>"));
}

#[test]
fn a_dependencys_types_come_from_its_jar() {
    let project = Project::new()
        .with_jar(&[("org/slf4j/Logger", "interface org/slf4j/Logger\n info (Ljava/lang/String;)V")])
        .with_jar(&[(
            "shop/data/Orders",
            "interface shop/data/Orders <T:Ljava/lang/Object;>Ljava/lang/Object;Lshop/data/Gone<TT;>;Ljava/util/Collection<TT;>;",
        )]);
    let library = project.library();

    let names = |type_name: &str| {
        let members = library.members(JAVA, type_name, MemberView::Outside).unwrap().into_iter();
        members.filter(|member| !member.is_common).map(|member| member.name).collect::<Vec<_>>()
    };
    assert_eq!(names("org.slf4j.Logger"), ["info"]);
    // Up to a type of the JDK's, past one that is nowhere.
    assert_eq!(names("shop.data.Orders<Order>"), ["size", "stream"]);
    assert!(library.has_type("shop.data.Orders"));
    assert!(!library.has_type("shop.data.Gone") && !library.has_type("shop.Order") && !library.has_type(""));
}

#[test]
fn kotlin_sees_getters_as_properties_and_no_continuation() {
    let project = Project::new().with_jar(&[
        (
            "shop/Order",
            "shop/Order
            getYear ()I
            getURLPath ()Ljava/lang/String;
            isPaid ()Z
            get (I)Ljava/lang/Object;
            pay-WZ4Q5Ns (I)V
            load (ILkotlin/coroutines/Continuation<-Lshop/Order;>;)Ljava/lang/Object;",
        ),
        ("shop/Shop", "shop/Shop\n static Companion Lshop/Shop$Companion;\n type Companion"),
        ("shop/Shop$Companion", "shop/Shop$Companion\n open ()Lshop/Shop;"),
        ("shop/Tills", "shop/Tills\n static INSTANCE Lshop/Tills;\n count ()I"),
    ]);
    let library = project.library();

    assert_eq!(
        listed(&library, KOTLIN, "shop.Order", MemberView::Outside),
        ["year: Int", "urlPath: String", "isPaid: Boolean", "get(Int): Any", "load(Int): Order"]
    );
    assert_eq!(listed(&library, KOTLIN, "shop.Shop", MemberView::Static)[0], "open(): Shop");
    assert_eq!(listed(&library, KOTLIN, "shop.Tills", MemberView::Static)[0], "count(): Int");
    let type_of = |type_name: &str, name: &str, arguments| {
        library.member_type(KOTLIN, type_name, &MemberStep { arguments, ..call(name) }).map(|(written, _)| written)
    };
    assert_eq!(type_of("shop.Order", "urlPath", None).as_deref(), Some("java.lang.String"));
    assert_eq!(type_of("shop.Order", "load", Some(1)).as_deref(), Some("shop.Order"));
    assert_eq!(type_of("shop.Shop", "open", Some(0)).as_deref(), Some("shop.Shop"));
}

/// Kotlin has a `String` of its own, but a chain can go through the JDK's.
#[test]
fn a_type_kotlin_has_its_own_of_has_no_members_there() {
    let library = Project::new().library();

    assert_eq!(library.members(KOTLIN, "java.util.List<Order>", MemberView::Outside), None);
    assert!(library.members(JAVA, "java.util.List<Order>", MemberView::Outside).is_some());
    let step = MemberStep { arguments: Some(1), ..call("get") };
    assert_eq!(library.member_type(KOTLIN, "java.util.List<Order>", &step).unwrap().0, "Order");
}

#[test]
fn arrays_are_shown_in_each_languages_words() {
    let texts = ["int[]", "java.lang.String[]", "java.lang.Object[]", "int[][]", "java.lang.Object..."];
    assert_eq!(texts.map(|text| shown(text, true)), ["IntArray", "Array<String>", "Array<Any>", "Array<IntArray>", "Any..."]);
    assert_eq!(texts.map(|text| shown(text, false)), ["int[]", "String[]", "Object[]", "int[][]", "Object..."]);
}

#[test]
fn the_jdk_is_the_one_of_the_projects_release() {
    let dir = tempfile::tempdir().unwrap();
    let home = |name: &str| dir.path().join(name);
    let with = |member: &str| format!("java/lang/Object\n {member} ()V");
    jdk(&home("new"), 26, &[&with("in26")]);
    let older = class(&with("in17"));
    jar(&home("new").join("lib").join("ct.sym"), &[("GH/java.base/java/lang/Object.sig", &older)]);
    jdk(&home("lts"), 21, &[&with("in21")]);
    std::fs::create_dir_all(home("old")).unwrap();
    std::fs::write(home("old").join("release"), "JAVA_VERSION=\"1.8.0_402\"\n").unwrap();
    jar(&home("old").join("jre").join("lib").join("rt.jar"), &[("java/lang/Object.class", &class(&with("in8")))]);
    let homes = || vec![home("none"), home("new"), home("lts"), home("old")];
    let member = |project: &Path| {
        let library = JvmLibrary::open(project, &[], homes).unwrap();
        library.members(JAVA, "java.lang.Object", MemberView::Outside).unwrap()[0].name.clone()
    };

    for (release, expected) in [("21", "in21"), ("8", "in8"), ("17", "in17"), ("11", "in26"), ("", "in26")] {
        std::fs::write(home(".java-version"), release).unwrap();
        assert_eq!(member(dir.path()), expected, "Java {release}");
    }
    assert!(JvmLibrary::open(dir.path(), &[], Vec::new).is_none());
}

/// Set `FOXGARDEN_JDK` to a JDK 9 or later.
#[test]
#[ignore = "needs a real JDK"]
fn a_real_jdk_tells_its_types_members() {
    let home = PathBuf::from(std::env::var_os("FOXGARDEN_JDK").expect("FOXGARDEN_JDK"));
    let library = JvmLibrary::open(Path::new(""), &[], || vec![home.clone()]).unwrap();

    let list = listed(&library, JAVA, "java.util.List<Order>", MemberView::Outside);
    for member in ["get(int): Order", "stream(): Stream<Order>", "forEach(Consumer<? super Order>): void", "hashCode(): int, common"] {
        assert!(list.iter().any(|listed| listed == member), "{member} in {list:#?}");
    }
    let of_date = listed(&library, JAVA, "java.time.LocalDate", MemberView::Static);
    assert!(of_date.iter().any(|listed| listed == "now(ZoneId): LocalDate"), "{of_date:#?}");
    assert!(library.has_type("java.util.Map.Entry") && library.has_type("java.sql.Connection"));
    for (type_name, values, expected) in [
        ("java.util.ArrayList", &["java.util.List<Order>"][..], "java.util.ArrayList<Order>"),
        ("java.util.ArrayList", &["int"], "java.util.ArrayList<?>"),
        ("java.util.HashMap", &["java.util.Map<Order, java.lang.Long>"], "java.util.HashMap<Order, java.lang.Long>"),
        ("java.util.concurrent.atomic.AtomicReference", &["Order"], "java.util.concurrent.atomic.AtomicReference<Order>"),
        ("java.lang.ThreadLocal", &["Order"], ""),
    ] {
        let created = MemberStep { kind: StepKind::Creation, ..given("created", values) };
        let told = library.member_type(JAVA, type_name, &created).map(|(written, _)| written).unwrap_or_default();
        assert_eq!(told, expected, "{type_name} {values:?}");
    }
}

#[test]
fn the_jdks_sources_name_what_its_methods_take() {
    let dir = tempfile::tempdir().unwrap();
    crate::test_classes::jdk(dir.path(), 21, &["java/lang/Object", "java/util/Box\nput (Ljava/lang/String;I)V"]);
    let of_box = |library: &JvmLibrary| {
        let put = library.overloads(JAVA, "java.util.Box", MemberView::Outside, "put");
        put.into_iter().flat_map(|put| put.params).map(|(_, name)| name).collect::<Vec<_>>()
    };
    let open = || JvmLibrary::open(Path::new(""), &[], || vec![dir.path().to_path_buf()]).unwrap();
    assert_eq!(of_box(&open()).len(), 2);
    let without = of_box(&open());

    let source = b"package java.util;\npublic class Box { public void put(String label, int at) {} }";
    crate::test_classes::jar(&dir.path().join("lib/src.zip"), &[("java.base/java/util/Other.java", b"class Other {}")]);
    assert_eq!(of_box(&open()), without);
    crate::test_classes::jar(&dir.path().join("lib/src.zip"), &[("java.base/java/util/Box.java", source)]);
    assert_eq!(of_box(&open()), ["label", "at"]);
}

#[test]
fn a_librarys_sources_name_what_its_interfaces_take() {
    let dir = tempfile::tempdir().unwrap();
    crate::test_classes::jdk(&dir.path().join("jdk"), 21, &["java/lang/Object"]);
    let bytes = class("interface org/lib/Orders\n    find (Ljava/lang/String;I)V");
    let source: &[u8] = b"package org.lib;\npublic interface Orders { void find(String label, int limit); }";
    // Where Maven keeps the sources, and where Gradle does.
    for (library, sources) in [("m2/orders-1.jar", "m2/orders-1-sources.jar"), ("files-2.1/org.lib/orders/1/aa/orders-1.jar", "files-2.1/org.lib/orders/1/bb/orders-1-sources.jar")] {
        let (library, sources) = (dir.path().join(library), dir.path().join(sources));
        [&library, &sources].iter().for_each(|jar| std::fs::create_dir_all(jar.parent().unwrap()).unwrap());
        jar(&library, &[("org/lib/Orders.class", &bytes)]);
        let names = || {
            let opened = JvmLibrary::open(dir.path(), std::slice::from_ref(&library), || vec![dir.path().join("jdk")]).unwrap();
            let find = opened.overloads(JAVA, "org.lib.Orders", MemberView::Outside, "find");
            find.into_iter().flat_map(|find| find.params).map(|(_, name)| name).collect::<Vec<_>>()
        };
        assert!(names().iter().all(|name| name != "label"));
        jar(&sources, &[("org/lib/Orders.java", source)]);
        assert_eq!(names(), ["label", "limit"]);
    }
}

/// Set `FOXGARDEN_JDK` to a JDK that has its `lib/src.zip`.
#[test]
#[ignore = "needs a real JDK"]
fn a_real_jdks_sources_name_what_its_methods_take() {
    let home = PathBuf::from(std::env::var_os("FOXGARDEN_JDK").expect("FOXGARDEN_JDK"));
    let library = JvmLibrary::open(Path::new(""), &[], || vec![home.clone()]).unwrap();
    let of_list = library.overloads(JAVA, "java.util.List<Order>", MemberView::Outside, "add");
    let names: Vec<Vec<&str>> = of_list.iter().map(|add| add.params.iter().map(|(_, name)| name.as_str()).collect()).collect();
    assert_eq!(names, [vec!["e"], vec!["index", "element"]]);

    let Jdk::Image(image) = &library.jdk else { panic!("not an image") };
    let (mut all, mut without, mut slowest) = (0, Vec::new(), (std::time::Duration::ZERO, String::new()));
    for name in image.names().into_iter().filter(|name| ["java/util/", "java/lang/", "java/io/", "java/time/"].iter().any(|of| name.starts_with(of))) {
        let Some(found) = library.find(&dotted(&name)) else { continue };
        let started = std::time::Instant::now();
        let named = library.with_names(&found);
        slowest = slowest.max((started.elapsed(), name.clone()));
        let takes_some = |method: &&Member| is_written(method) && method.access & (PUBLIC | PROTECTED) != 0 && !method.signature.contains("()");
        for method in named.class.methods.iter().filter(takes_some) {
            all += 1;
            if method.parameters.is_empty() {
                without.push(format!("{name} {} {}", method.name, method.signature));
            }
        }
    }
    println!("{all} methods, {} without names, slowest {slowest:?}\n{:#?}", without.len(), &without[..without.len().min(40)]);
    assert!(without.len() * 50 < all);
}

#[test]
fn a_package_is_known_by_any_class_in_it() {
    let library = Project::new().with_jar(&[("org/lib/FlowsKt", "org/lib/FlowsKt\nstatic flow ()V")]).library();
    assert!(library.has_package("org.lib") && library.has_package("java.util"));
    assert!(library.has_all_of("java.util") && !library.has_all_of("org.lib") && !library.has_all_of("java.other"));
    assert!(!library.has_package("org") && !library.has_package("org.lib.FlowsKt") && !library.has_package("org.other"));
}

#[test]
fn static_methods_are_named_with_what_they_are_called_on() {
    let project = Project::new().with_jar(&[
        ("org/junit/Assert", "org/junit/Assert\nstatic assertSame (II)V\nstatic private assertHidden (I)V\nassertOwn (I)V"),
        ("org/other/Checks", "org/other/Checks\nstatic assertOther (I)V"),
    ]);
    crate::test_classes::jdk(&project.dir.path().join("jdk"), 21, &["java/lang/Object", "java/util/Objects\nstatic requireNonNull (Ljava/lang/Object;)Ljava/lang/Object;"]);
    let library = project.library();
    let named = |language_id: &str, typed: &str| -> Vec<String> {
        let names = library.names(language_id, typed, 30).into_iter();
        names.map(|free| format!("{} {}", free.qualified_name, free.holder.unwrap_or_default())).collect()
    };
    for language_id in [JAVA, KOTLIN] {
        assert_eq!(named(language_id, "assert"), ["org.junit.Assert.assertSame "], "{language_id}");
    }
    assert_eq!(named(JAVA, "requ"), ["java.util.Objects.requireNonNull java.util.Objects"]);
    assert_eq!(named(KOTLIN, "requ"), [""; 0]);
}

#[test]
fn names_are_those_of_the_public_classes_a_file_can_import() {
    let project = Project::new().with_jar(&[
        ("org/lib/List", "org/lib/List"),
        ("org/lib/Listing", "org/lib/Listing"),
        ("org/lib/ListHelper", "hidden org/lib/ListHelper"),
    ]);
    let library = project.library();
    let names = |language_id: &str, prefix: &str, limit: usize| -> Vec<String> {
        library.names(language_id, prefix, limit).into_iter().map(|free| free.qualified_name).collect()
    };

    assert_eq!(names(JAVA, "Li", 9), ["java.util.List", "org.lib.List", "org.lib.Listing"]);
    assert_eq!(names(JAVA, "Li", 2), ["java.util.List", "org.lib.List"]);
    assert_eq!(names(JAVA, "Entry", 9), ["java.util.Map.Entry"]);
    // Kotlin has a `List` of its own.
    assert_eq!(names(KOTLIN, "Li", 9), ["org.lib.List", "org.lib.Listing"]);
}

/// Run with `--release --ignored --nocapture`, `FOXGARDEN_JDK` a JDK's home and
/// `FOXGARDEN_JARS` jars joined by `:`: what the names cost, and the first ones.
#[test]
#[ignore = "a measurement, not a check"]
fn the_cost_of_the_names_of_real_libraries() {
    let home = PathBuf::from(std::env::var("FOXGARDEN_JDK").expect("FOXGARDEN_JDK"));
    let jars: Vec<PathBuf> = std::env::var("FOXGARDEN_JARS").expect("FOXGARDEN_JARS").split(':').map(PathBuf::from).collect();
    let dir = tempfile::tempdir().unwrap();
    let start = std::time::Instant::now();
    let library = JvmLibrary::open(dir.path(), &jars, || vec![home.clone()]).unwrap();
    println!("{} jars opened in {:?}", jars.len(), start.elapsed());
    for language_id in [JAVA, KOTLIN] {
        for prefix in ["Str", "List", "Lis", "Resp", "ResponseE", "Abs", "Com", "Arr", "lis", "listO", "pri", "NPE", "ResEn", "StBu", "lO"] {
            let mut took = Vec::new();
            let mut names = Vec::new();
            for _ in 0..2 {
                let start = std::time::Instant::now();
                names = library.names(language_id, prefix, 30);
                took.push(start.elapsed());
            }
            let first: Vec<&str> = names.iter().take(7).map(|free| free.qualified_name.as_str()).collect();
            println!("{language_id} {prefix}: {took:?} {} {first:?}", names.len());
        }
    }
}

#[test]
fn every_overload_of_a_method_is_told() {
    let project = Project::new().with_jar(&[
        ("shop/Base", "shop/Base <T:Ljava/lang/Object;>Ljava/lang/Object;\n <init> (TT;)V\n add (TT;)V\n static of (I)V"),
        (
            "shop/Order",
            "shop/Order Lshop/Base<Ljava/lang/String;>;\n <init> ()V\n varargs <init> (I[Ljava/lang/String;)V\n private <init> (J)V\n add (I)V\n add (IJ)V\n add (Ljava/lang/String;)V\n getTotal ()I",
        ),
    ]);
    let library = project.library();
    let told = |language_id: &str, type_name: &str, view: MemberView, name: &str| -> Vec<String> {
        let overloads = library.overloads(language_id, type_name, view, name).into_iter();
        let types = |member: &TypeMember| member.params.iter().map(|(type_, _)| type_.clone()).collect::<Vec<_>>().join(", ");
        overloads.map(|member| format!("{}({})", member.name, types(&member))).collect()
    };
    assert_eq!(told(JAVA, "java.lang.String", MemberView::Outside, "split"), ["split(String)", "split(String, int)"]);
    assert_eq!(told(JAVA, "java.lang.String", MemberView::Static, "format"), ["format(String, Object...)"]);
    assert_eq!(told(JAVA, "java.util.List<Order>", MemberView::Outside, "remove"), ["remove(int)", "remove(Object)"]);
    // What is overridden once.
    assert_eq!(told(JAVA, "shop.Order", MemberView::Outside, "add"), ["add(int)", "add(int, long)", "add(String)"]);
    assert_eq!(told(JAVA, "shop.Order", MemberView::Constructors, "Order"), ["Order()", "Order(int, String...)"]);
    assert_eq!(told(KOTLIN, "shop.Order", MemberView::Constructors, "Order"), ["Order()", "Order(Int, String...)"]);
    assert_eq!(told(JAVA, "shop.Base", MemberView::Constructors, "Base"), ["Base(T)"]);
    assert_eq!(told(JAVA, "shop.Base<Long>", MemberView::Constructors, "Base"), ["Base(Long)"]);
    assert_eq!(told(JAVA, "static java.lang.String|shop.Base", MemberView::Inside, "format"), ["format(String, Object...)"]);
    assert_eq!(told(JAVA, "shop.Nowhere", MemberView::Outside, "add"), [""; 0]);
}

/// The step to the parameter `index` of the `count` of a function given to
/// `name` after values of the types `before`.
fn of_lambda(name: &str, before: &[&str], index: usize, count: usize) -> MemberStep {
    let all: Vec<&str> = before.iter().copied().chain(["->?"]).collect();
    let mut step = given(name, &all);
    step.given.last_mut().unwrap().type_ = None;
    let parameter = fg_extension::LambdaParameter { function: before.len(), index, count, otherwise: None };
    MemberStep { kind: StepKind::LambdaParameter(parameter), ..step }
}

#[test]
fn a_lambdas_parameter_is_what_the_method_gives_it() {
    let project = Project::new().with_jar(&[
        ("org/data/Customizer", "interface org/data/Customizer <T:Ljava/lang/Object;>Ljava/lang/Object;\n static none ()V\n abstract customize (TT;)V\n abstract equals (Ljava/lang/Object;)Z"),
        ("org/data/Named", "interface org/data/Named <N:Ljava/lang/Object;>Lorg/data/Customizer<TN;>;"),
        ("org/data/Row", "interface org/data/Row Ljava/lang/Object;\n abstract map (Lorg/data/Csrf;I)Ljava/lang/Object;"),
        ("org/data/Csrf", "org/data/Csrf <B:Ljava/lang/Object;>Ljava/lang/Object;"),
        (
            "org/data/Http",
            "org/data/Http Lorg/data/Base<Lorg/data/Http;>;
            csrf (Lorg/data/Customizer<Lorg/data/Csrf<Lorg/data/Http;>;>;)Lorg/data/Http;
            named (Lorg/data/Named<Lorg/data/Csrf<*>;>;)V
            query (Ljava/lang/String;Lorg/data/Row;)V
            query (Ljava/lang/String;Lorg/data/Customizer<Lorg/data/Http;>;)V
            plain (Lorg/data/Csrf<*>;)V",
        ),
        ("org/data/Base", "org/data/Base <S:Ljava/lang/Object;>Ljava/lang/Object;\n with (Lorg/data/Customizer<-TS;>;)V"),
    ]);
    let library = project.library();
    for language_id in [JAVA, KOTLIN] {
        let of = |type_name: &str, step: MemberStep| library.member_type(language_id, type_name, &step).map(|(written, _)| written);
        for (step, expected) in [
            (of_lambda("csrf", &[], 0, 1), Some("org.data.Csrf<org.data.Http>")),
            (of_lambda("csrf", &[], 0, 2), None),
            (of_lambda("named", &[], 0, 1), Some("org.data.Csrf<?>")),
            (of_lambda("query", &["java.lang.String"], 0, 1), Some("org.data.Http")),
            (of_lambda("query", &["java.lang.String"], 0, 2), Some("org.data.Csrf")),
            (of_lambda("with", &[], 0, 1), Some("org.data.Http")),
            (of_lambda("plain", &[], 0, 1), None),
            (of_lambda("missing", &[], 0, 1), None),
        ] {
            assert_eq!(of("org.data.Http", step.clone()).as_deref(), expected, "{language_id} {step:?}");
        }
        // A method of the project's takes one of the library's.
        let taken = |type_name: &str, index: usize, count: usize| {
            of(type_name, MemberStep { arguments: None, kind: StepKind::ValueTaken { index, count }, ..call("") })
        };
        assert_eq!(taken("org.data.Customizer<Order>", 0, 1).as_deref(), Some("Order"));
        assert_eq!(taken("org.data.Named<Order>", 0, 1).as_deref(), Some("Order"));
        assert_eq!(taken("org.data.Customizer<Order>", 0, 2), None);
        assert_eq!(taken("org.data.Customizer", 0, 1), None);
        assert_eq!(taken("org.data.Http", 0, 1), None);
    }
    let types: &[(&str, bool)] = &[("csrf", false), ("query", true)];
    for (name, depends) in types {
        assert_eq!(library.depends_on_arguments(JAVA, "org.data.Http", &of_lambda(name, &["java.lang.String"], 0, 1)), *depends, "{name}");
    }
}

/// With `FOXGARDEN_JDK` a JDK's home and `FOXGARDEN_JARS` jars joined by `:`,
/// Spring Security's `spring-security-config` and `spring-security-web` and
/// `spring-tx` among them.
#[test]
#[ignore = "needs real libraries"]
fn a_lambdas_parameter_is_told_by_real_libraries() {
    let home = PathBuf::from(std::env::var("FOXGARDEN_JDK").expect("FOXGARDEN_JDK"));
    let jars: Vec<PathBuf> = std::env::var("FOXGARDEN_JARS").expect("FOXGARDEN_JARS").split(':').map(PathBuf::from).collect();
    let dir = tempfile::tempdir().unwrap();
    let library = JvmLibrary::open(dir.path(), &jars, || vec![home.clone()]).unwrap();
    const HTTP: &str = "org.springframework.security.config.annotation.web.builders.HttpSecurity";
    let shown = |language_id: &str, type_name: &str, step: MemberStep| {
        library.member_type(language_id, type_name, &step).map(|(written, _)| without_packages(&written)).unwrap_or_default()
    };
    for (type_name, step, expected) in [
        (HTTP, of_lambda("csrf", &[], 0, 1), "CsrfConfigurer<HttpSecurity>"),
        (HTTP, of_lambda("authorizeHttpRequests", &[], 0, 1), "AuthorizeHttpRequestsConfigurer.AuthorizationManagerRequestMatcherRegistry"),
        (HTTP, of_lambda("sessionManagement", &[], 0, 1), "SessionManagementConfigurer<HttpSecurity>"),
        (HTTP, of_lambda("oauth2ResourceServer", &[], 0, 1), "OAuth2ResourceServerConfigurer<HttpSecurity>"),
        ("org.springframework.transaction.support.TransactionTemplate", of_lambda("executeWithoutResult", &[], 0, 1), "TransactionStatus"),
        ("org.springframework.transaction.support.TransactionTemplate", of_lambda("execute", &[], 0, 1), "TransactionStatus"),
        ("java.util.List<Order>", of_lambda("forEach", &[], 0, 1), "Order"),
        ("java.util.List<Order>", of_lambda("sort", &[], 1, 2), "Order"),
        ("java.util.List<Order>", of_lambda("removeIf", &[], 0, 1), "Order"),
        ("java.util.Map<Long, Order>", of_lambda("forEach", &[], 1, 2), "Order"),
        ("java.util.Map<Long, Order>", of_lambda("computeIfAbsent", &["Long"], 0, 1), "Long"),
        ("java.util.Map<Long, Order>", of_lambda("computeIfPresent", &["Long"], 1, 2), "Order"),
        ("java.util.Map<Long, Order>", of_lambda("merge", &["Long", "Order"], 1, 2), "Order"),
        ("java.util.Optional<Order>", of_lambda("ifPresentOrElse", &[], 0, 1), ""),
        ("java.util.Optional<Order>", of_lambda("map", &[], 0, 1), "Order"),
        ("java.util.stream.Stream<Order>", of_lambda("filter", &[], 0, 1), "Order"),
        ("java.util.stream.Stream<Order>", of_lambda("reduce", &["Order"], 0, 2), "Order"),
        ("java.util.concurrent.CompletableFuture<Order>", of_lambda("thenAccept", &[], 0, 1), "Order"),
        ("java.util.concurrent.CompletableFuture<Order>", of_lambda("whenComplete", &[], 0, 2), "Order"),
        ("java.util.concurrent.CompletableFuture<Order>", of_lambda("whenComplete", &[], 1, 2), "Throwable"),
        ("java.util.concurrent.CompletableFuture<Order>", of_lambda("exceptionally", &[], 0, 1), "Throwable"),
        ("java.util.stream.IntStream", of_lambda("mapToObj", &[], 0, 1), "Integer"),
        // Given to a constructor.
        ("java.util.PriorityQueue<Order>", MemberStep { type_arguments: vec!["Order".to_string()], ..of_lambda("<init>", &[], 1, 2) }, "Order"),
        ("java.util.PriorityQueue<Order>", MemberStep { type_arguments: vec!["Order".to_string()], ..of_lambda("<init>", &["int"], 0, 2) }, "Order"),
        ("java.util.TreeMap<Order, Long>", MemberStep { type_arguments: vec!["Order".to_string(), "Long".to_string()], ..of_lambda("<init>", &[], 0, 2) }, "Order"),
        ("java.util.PriorityQueue", of_lambda("<init>", &[], 0, 2), ""),
        ("java.util.stream.Stream", of_lambda("iterate", &["Order"], 0, 1), "Order"),
    ] {
        assert_eq!(shown(JAVA, type_name, step.clone()), expected, "{type_name} {}", step.name);
    }
}

#[test]
fn kotlin_gives_a_lambda_to_a_method_that_takes_a_functional_interface() {
    let http = "web/Http
        csrf (Lweb/Customizer<Lweb/Csrf;>;)Lweb/Http;
        csrf ()Lweb/Http;
        any (Lweb/Http$Matcher;)V
        listen (Lweb/Listener;)V
        pair (Lweb/Pair;)V
        shut (Ljava/io/Shut;)V
        add (ILweb/Customizer<Lweb/Csrf;>;)V
        onEnd (Lkotlin/jvm/functions/Function0<Lkotlin/Unit;>;)V
        each (Lkotlin/jvm/functions/Function2<-Ljava/lang/String;-Lweb/Csrf;Lkotlin/Unit;>;)V
        query (Ljava/lang/String;Lweb/Mapper<Lweb/Csrf;>;)V";
    let project = Project::new().with_jar(&[
        ("web/Http", http),
        ("web/Customizer", "functional interface web/Customizer <T:Ljava/lang/Object;>Ljava/lang/Object;\n abstract customize (TT;)V"),
        ("web/Mapper", "functional interface web/Mapper <T:Ljava/lang/Object;>Ljava/lang/Object;\n abstract map (ITT;)V"),
        ("web/Http$Matcher", "functional interface web/Http$Matcher\n abstract matches ()Z"),
        // Nothing says that it stands for a function, but it may.
        ("web/Listener", "interface web/Listener\n abstract heard ()V"),
        ("web/Pair", "interface web/Pair\n abstract one ()V\n abstract two ()V"),
        // The JDK would say so.
        ("java/io/Shut", "interface java/io/Shut\n abstract shut ()V"),
    ]);
    let library = project.library();
    let methods = |language_id: &str| {
        let members = library.members(language_id, "web.Http", MemberView::Outside).unwrap().into_iter().filter(|member| !member.is_common);
        members.map(|member| (member.name, member.params.len(), as_written(&member.lambda))).collect::<Vec<_>>()
    };
    let told = |name: &str, params: usize, lambda: &str| (name.to_string(), params, lambda.to_string());
    // `csrf { }` and `csrf()` are two.
    assert_eq!(
        methods(KOTLIN),
        [
            told("csrf", 1, "{ }"),
            told("csrf", 0, ""),
            told("any", 1, "{ }"),
            told("listen", 1, "{ }"),
            told("pair", 1, ""),
            told("shut", 1, ""),
            told("add", 2, "() { }"),
            told("onEnd", 1, "{ }"),
            told("each", 1, "{ s, csrf -> }"),
            told("query", 2, "() { i, csrf -> }"),
        ]
    );
    assert_eq!(
        methods(JAVA),
        [
            told("csrf", 1, ""),
            told("any", 1, ""),
            told("listen", 1, ""),
            told("pair", 1, ""),
            told("shut", 1, ""),
            told("add", 2, ""),
            told("onEnd", 1, ""),
            told("each", 1, ""),
            told("query", 2, ""),
        ]
    );
}

#[test]
fn what_a_class_may_override_is_told_as_java_writes_it() {
    let project = Project::new().with_jar(&[(
        "shop/Base",
        "shop/Base <T:Ljava/lang/Object;>Ljava/lang/Object;
        find(id,kinds) (Ljava/lang/Long;[Ljava/util/List<TT;>;)Ljava/util/List<TT;>;
        call (Ljava/lang/reflect/Method;)V
        static of ()V",
    )]);

    let members = project.library().members(JAVA, "shop.Base<shop.Order>", MemberView::Overridable).unwrap();

    let written: Vec<String> = members.iter().filter(|member| !member.is_common).map(|member| {
        let params: Vec<String> = member.params.iter().map(|(type_, name)| format!("{type_} {name}")).collect();
        format!("{} {}({})", member.type_text, member.name, params.join(", "))
    }).collect();
    assert_eq!(written[..2], ["java.util.List<shop.Order> find(Long id, java.util.List<shop.Order>[] kinds)", "void call(java.lang.reflect.Method )"]);
}

/// The packages end in a `.` and the functions in `()`.
fn importable(library: &JvmLibrary, language_id: &str, within: &str) -> Vec<String> {
    use fg_extension::ImportableKind::{Function, Package, Type};
    let shown = |found: fg_extension::Importable| match found.kind {
        Package => format!("{}.", found.name),
        Type => found.name,
        Function => format!("{}()", found.name),
    };
    library.importable(language_id, within).into_iter().map(shown).collect()
}

#[test]
fn an_import_goes_on_with_the_packages_and_types_right_in_what_is_written() {
    let project = Project::new().with_jar(&[
        ("org/lib/Order", "org/lib/Order"),
        ("org/lib/Hidden", "hidden org/lib/Hidden"),
        ("org/library/Other", "org/library/Other"),
        ("org/lib/deep/er/Inner", "org/lib/deep/er/Inner"),
    ]);
    let library = project.library();
    assert_eq!(importable(&library, JAVA, ""), ["java.", "org."]);
    assert_eq!(importable(&library, JAVA, "java"), ["lang.", "util."]);
    assert_eq!(importable(&library, JAVA, "java.util"), ["Collection", "List", "Map", "stream."]);
    assert_eq!(importable(&library, JAVA, "java.util.Map"), ["Entry"]);
    assert_eq!(importable(&library, JAVA, "org"), ["lib.", "library."]);
    assert_eq!(importable(&library, JAVA, "org.lib"), ["Order", "deep."]);
    assert_eq!(importable(&library, JAVA, "org.lib.deep"), ["er."]);
    assert!(importable(&library, JAVA, "org.li").is_empty());
}

/// Run as `the_cost_of_the_names_of_real_libraries`.
#[test]
#[ignore = "a measurement, not a check"]
fn the_cost_of_an_import_in_real_libraries() {
    let home = PathBuf::from(std::env::var("FOXGARDEN_JDK").expect("FOXGARDEN_JDK"));
    let jars: Vec<PathBuf> = std::env::var("FOXGARDEN_JARS").expect("FOXGARDEN_JARS").split(':').map(PathBuf::from).collect();
    let dir = tempfile::tempdir().unwrap();
    let library = JvmLibrary::open(dir.path(), &jars, || vec![home.clone()]).unwrap();
    for language_id in [JAVA, KOTLIN] {
        for within in ["", "java", "java.util", "java.util.concurrent", "org.springframework.core", "org.springframework.util", "org.hibernate.internal", "kotlin", "kotlin.collections", "kotlinx", "kotlinx.coroutines"] {
            let start = std::time::Instant::now();
            let found = importable(&library, language_id, within);
            println!("{language_id} {within}: {} in {:?}: {:?}", found.len(), start.elapsed(), &found[..found.len().min(14)]);
        }
    }
}
