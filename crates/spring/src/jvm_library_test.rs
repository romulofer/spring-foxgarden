use super::*;
use crate::JAVA;
use crate::library_types::call;
use crate::test_classes::{class, jar, jdk};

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
                is_the_receivers: false,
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
    let given = given.iter().map(|written| fg_extension::GivenValue {
        range: 0..0,
        is_function: written.starts_with("->"),
        type_: Some(fg_extension::ReceiverType {
            type_name: written.trim_start_matches("->").to_string(),
            source_name: String::new(),
            view: MemberView::Outside,
            in_this_file: false,
            library_names: Vec::new(),
            steps: Vec::new(),
            is_the_receivers: false,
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
    assert_eq!(names(JAVA, "Entry", 9), Vec::<String>::new());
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
