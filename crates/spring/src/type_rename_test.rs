use super::*;
use fg_extension::apply_save_edits;

/// A project's files, each a path and its text.
fn files(files: &[(&str, &str)]) -> Vec<ProjectSource> {
    let language = |path: &str| match path.rsplit('.').next() {
        Some("java") => Some(JAVA),
        Some("kt") => Some(KOTLIN),
        _ => None,
    };
    files.iter().map(|(path, text)| ProjectSource { path: PathBuf::from(path), language_id: language(path), text: text.to_string() }).collect()
}

/// Renames the type named behind the first `|` in `project`.
fn rename(project: &[(&str, &str)], new_name: &str) -> (Vec<ProjectSource>, Option<Result<TypeRename, TypeRenameError>>) {
    let mut files = files(project);
    let (file, byte) = files.iter().enumerate().find_map(|(at, file)| Some((at, file.text.find('|')?))).expect("a caret");
    files[file].text.remove(byte);
    let answer = rename_type(TypeRenameRequest { files: &files, file, byte, new_name });
    (files, answer)
}

/// The files as the renaming leaves them, with all variables.
fn renamed_to(project: &[(&str, &str)], new_name: &str) -> (Vec<String>, TypeRename) {
    let (files, answer) = rename(project, new_name);
    let answer = answer.expect("a type").expect("a new name");
    let all = answer.edits.iter().chain(answer.variables.iter().flat_map(|variables| &variables.edits));
    let texts = files.iter().map(|file| {
        let edits: Vec<SaveEdit> = all.clone().filter(|(path, _)| *path == file.path).flat_map(|(_, edits)| edits.clone()).collect();
        apply_save_edits(&file.text, &edits).unwrap_or_else(|| panic!("edits overlap: {edits:?}"))
    });
    (texts.collect(), answer)
}

fn assert_renamed(project: &[(&str, &str)], new_name: &str, expected: &[&str]) -> TypeRename {
    let (texts, answer) = renamed_to(project, new_name);
    for (text, expected) in texts.iter().zip(expected) {
        assert_eq!(text, expected);
    }
    answer
}

fn kept(answer: &TypeRename) -> Vec<&str> {
    answer.kept.iter().map(|kept| kept.name.as_str()).collect()
}

const DECLARED: (&str, &str) = ("a/SomeClass.java", "package a;\npublic class |SomeClass { public SomeClass() { } }");

#[test]
fn a_class_is_renamed_in_java_and_kotlin_with_its_file() {
    let answer = assert_renamed(
        &[
            DECLARED,
            ("b/Use.java", "package b;\nimport a.SomeClass;\nclass Use extends Base<SomeClass> { SomeClass get() { return new SomeClass(); } Object o = SomeClass.class; }"),
            ("b/use.kt", "package b\nimport a.SomeClass\nfun use(): SomeClass? = SomeClass()\nval type = SomeClass::class"),
            ("a/Near.java", "package a;\nclass Near { java.util.List<SomeClass[]> all() { return null; } // All of them.\n SomeClass one; }"),
            ("c/Full.kt", "package c\nfun full(): a.SomeClass = a.SomeClass()"),
        ],
        "Other",
        &[
            "package a;\npublic class Other { public Other() { } }",
            "package b;\nimport a.Other;\nclass Use extends Base<Other> { Other get() { return new Other(); } Object o = Other.class; }",
            "package b\nimport a.Other\nfun use(): Other? = Other()\nval type = Other::class",
            "package a;\nclass Near { java.util.List<Other[]> all() { return null; } // All of them.\n Other one; }",
            "package c\nfun full(): a.Other = a.Other()",
        ],
    );
    assert_eq!(answer.old_name, "SomeClass");
    assert_eq!(answer.moved, [(PathBuf::from("a/SomeClass.java"), PathBuf::from("a/Other.java"))]);
}

#[test]
fn a_type_is_renamed_from_where_it_is_used() {
    for (path, text) in [
        ("b/Use.java", "package b;\nimport a.SomeClass;\nclass Use { |SomeClass x; }"),
        ("b/Use.java", "package b;\nimport a.|SomeClass;\nclass Use { }"),
        ("b/Use.java", "package b;\nimport a.*;\nclass Use { SomeClass| x; }"),
        ("b/Use.kt", "package b\nval x = a.|SomeClass()"),
        ("a/Use.kt", "package a\nval x: Some|Class? = null"),
    ] {
        let (_, answer) = rename(&[("a/SomeClass.java", "package a;\nclass SomeClass { }"), (path, text)], "Other");
        let answer = answer.unwrap_or_else(|| panic!("{text}")).unwrap();
        assert_eq!(answer.edits.len(), 2, "{text}");
    }
}

#[test]
fn what_is_no_type_of_the_project_is_left_to_others() {
    for text in [
        "package b;\nclass Use { String |name; }",
        "package b;\nclass Use { |String name; }",
        "package b;\nimport c.SomeClass;\nclass Use { |SomeClass x; }",
        "package b;\nclass Use { class |Inner { } }",
        "package b;\nclass Use { void |SomeClass() { } }",
    ] {
        assert!(rename(&[("a/SomeClass.java", "package a;\nclass SomeClass { }"), ("b/Use.java", text)], "Other").1.is_none(), "{text}");
    }
}

#[test]
fn another_type_of_the_same_name_stays() {
    let others = [
        ("c/SomeClass.java", "package c;\nclass SomeClass { SomeClass someClass; }"),
        ("c/Use.java", "package c;\nimport a.*;\nclass Use { SomeClass someClass; }"),
        ("d/Use.java", "package d;\nimport c.SomeClass;\nclass Use { SomeClass someClass; a.SomeClass x; }"),
        ("e/Use.kt", "package e\nimport a.SomeClass as Mine\nval mine = Mine()"),
        ("f/Use.java", "package f;\nimport a.*;\nclass Use { static class SomeClass { } SomeClass someClass; }"),
    ];
    let project: Vec<_> = std::iter::once(DECLARED).chain(others).collect();
    let (texts, _) = renamed_to(&project, "Other");
    assert_eq!(texts[1], others[0].1);
    assert_eq!(texts[2], others[1].1);
    assert_eq!(texts[3], "package d;\nimport c.SomeClass;\nclass Use { SomeClass someClass; a.Other x; }");
    assert_eq!(texts[4], "package e\nimport a.Other as Mine\nval mine = Mine()");
    assert_eq!(texts[5], others[4].1);
}

#[test]
fn a_new_name_that_cannot_be_is_refused() {
    let project = [DECLARED, ("a/Taken.java", "package a;\nclass Taken { }"), ("b/Use.java", "package b;\nimport a.SomeClass;\nimport c.Used;\nclass Use { SomeClass a; Used b; }")];
    for name in ["", "1a", "a b", "class", "a.B", "SomeClass"] {
        assert_eq!(rename(&project, name).1, Some(Err(TypeRenameError::NotAName)), "{name}");
    }
    assert_eq!(rename(&project, "Taken").1, Some(Err(TypeRenameError::Exists)));
    assert_eq!(rename(&project, "Used").1, Some(Err(TypeRenameError::TakenIn("b/Use.java".into()))));
    // In its package the name would go before `java.lang`'s.
    let near = [DECLARED, ("a/Near.java", "package a;\nclass Near { String a; }")];
    assert_eq!(rename(&near, "String").1, Some(Err(TypeRenameError::TakenIn("a/Near.java".into()))));
}

#[test]
fn variables_named_after_the_class_follow_in_java() {
    let answer = assert_renamed(
        &[
            DECLARED,
            (
                "b/Use.java",
                "package b;\nimport a.SomeClass;\nimport java.util.*;\n@Service\nclass Use {\n    private static final SomeClass DEFAULT_SOME_CLASS = null;\n    private final SomeClass someClass;\n    private List<SomeClass> someClasses;\n    /**\n     * @param someClass the SomeClass\n     */\n    Use(SomeClass someClass) { this.someClass = someClass; }\n    void run(SomeClass first) {\n        var newSomeClass = new SomeClass();\n        someClass.run(newSomeClass, DEFAULT_SOME_CLASS);\n        for (SomeClass someClass : someClasses) { someClass.stop(); }\n        someClasses.forEach(someClass -> someClass.stop());\n        someClasses.stream().map(someClass1 -> someClass1.someClass()).toList();\n        if (first instanceof SomeClass someClass2) someClass2.stop();\n    }\n    Object someClass(int a) { return someClass(1); }\n}\n",
            ),
        ],
        "OtherThing",
        &[
            "package a;\npublic class OtherThing { public OtherThing() { } }",
            "package b;\nimport a.OtherThing;\nimport java.util.*;\n@Service\nclass Use {\n    private static final OtherThing DEFAULT_OTHER_THING = null;\n    private final OtherThing otherThing;\n    private List<OtherThing> otherThings;\n    /**\n     * @param otherThing the OtherThing\n     */\n    Use(OtherThing otherThing) { this.otherThing = otherThing; }\n    void run(OtherThing first) {\n        var newOtherThing = new OtherThing();\n        otherThing.run(newOtherThing, DEFAULT_OTHER_THING);\n        for (OtherThing otherThing : otherThings) { otherThing.stop(); }\n        otherThings.forEach(otherThing -> otherThing.stop());\n        otherThings.stream().map(otherThing1 -> otherThing1.someClass()).toList();\n        if (first instanceof OtherThing otherThing2) otherThing2.stop();\n    }\n    Object someClass(int a) { return someClass(1); }\n}\n",
        ],
    );
    assert!(answer.kept.is_empty(), "{:?}", answer.kept);
    let of_name = |name: &str| answer.variables.iter().find(|variables| variables.old_name == name).map(|variables| (variables.new_name.as_str(), variables.count));
    assert_eq!(of_name("someClass"), Some(("otherThing", 4)));
    assert_eq!(of_name("someClasses"), Some(("otherThings", 1)));
}

#[test]
fn variables_named_after_the_class_follow_in_kotlin() {
    assert_renamed(
        &[
            DECLARED,
            (
                "b/Use.kt",
                "package b\nimport a.SomeClass\n@Service\nclass Use(private val someClass: SomeClass, val someClasses: List<SomeClass>) {\n    private val one = \"$someClass ${someClass.id}\"\n    fun run(): Any {\n        val newSomeClass = SomeClass()\n        this.someClass.run(newSomeClass)\n        someClasses.forEach { someClass -> someClass.stop() }\n        for (someClass in someClasses) someClass.stop()\n        when (val someClass = find()) { is SomeClass -> someClass.stop() }\n        return ::someClass\n    }\n}\n",
            ),
        ],
        "OtherThing",
        &[
            "package a;\npublic class OtherThing { public OtherThing() { } }",
            "package b\nimport a.OtherThing\n@Service\nclass Use(private val otherThing: OtherThing, val otherThings: List<OtherThing>) {\n    private val one = \"$otherThing ${otherThing.id}\"\n    fun run(): Any {\n        val newOtherThing = OtherThing()\n        this.otherThing.run(newOtherThing)\n        otherThings.forEach { otherThing -> otherThing.stop() }\n        for (otherThing in otherThings) otherThing.stop()\n        when (val otherThing = find()) { is OtherThing -> otherThing.stop() }\n        return ::otherThing\n    }\n}\n",
        ],
    );
}

/// The variables of `text`, a file that uses the class, that keep their name.
/// What is not named after the class has changed there, or the test fails.
fn kept_in(path: &str, text: &str, more: &[(&str, &str)]) -> Vec<String> {
    let project: Vec<_> = [DECLARED, (path, text)].into_iter().chain(more.iter().copied()).collect();
    let (texts, answer) = renamed_to(&project, "Other");
    let kept: Vec<String> = kept(&answer).into_iter().map(str::to_string).collect();
    if !kept.is_empty() {
        assert!(texts[1].contains("someClass"), "{}", texts[1]);
    }
    kept
}

#[test]
fn a_java_name_that_something_goes_by_is_kept() {
    let import = "package b;\nimport a.SomeClass;\n";
    for text in [
        "@Entity class Use { private SomeClass someClass; }",
        "@Data class Use { private SomeClass someClass; }",
        "class Use { private SomeClass someClass; SomeClass getSomeClass() { return someClass; } }",
        "class Use { public SomeClass someClass; }",
        "class Use { @Column private SomeClass someClass; }",
        "record Use(SomeClass someClass) { }",
        "class Use { @GetMapping void run(@RequestParam SomeClass someClass) { } }",
        "class Use { @GetMapping void run(SomeClass someClass) { } }",
        "class Use { @Cacheable(key = \"#someClass.id\") void run(SomeClass someClass) { } }",
        // The new name is taken.
        "class Use { void run(SomeClass someClass) { int other = 1; } }",
        "@Service class Use { private SomeClass someClass; void run() { x().someClass = null; } }",
    ] {
        assert_eq!(kept_in("b/Use.java", &format!("{import}{text}"), &[]), ["someClass"], "{text}");
    }
    for text in [
        "class Use { private SomeClass someClass; }",
        "class UseTest { @Autowired SomeClass someClass; void run() { someClass.run(); } }",
        "class Use { @PostMapping void run(@RequestBody SomeClass someClass) { } }",
        "class Use { @GetMapping void run(@RequestParam(\"a\") SomeClass someClass) { } }",
        "class Use { private SomeClass someClass; boolean same(Use use) { return use.someClass == someClass; } }",
    ] {
        assert_eq!(kept_in("b/Use.java", &format!("{import}{text}"), &[]), [""; 0], "{text}");
    }
    let given = format!("{import}class Base {{ @Autowired SomeClass someClass; }}");
    assert_eq!(kept_in("b/Base.java", &given, &[("b/Sub.java", "package b;\nclass Sub extends Base { void run() { someClass.run(); } }")]), ["someClass"]);
    let private = format!("{import}class Use {{ private SomeClass someClass; }}");
    let reflecting = ("b/UseTest.java", "package b;\nclass UseTest { void run() { ReflectionTestUtils.setField(use, \"someClass\", null); } }");
    assert_eq!(kept_in("b/Use.java", &private, &[reflecting]), ["someClass"]);
}

#[test]
fn a_kotlin_name_that_something_goes_by_is_kept() {
    let import = "package b\nimport a.SomeClass\n";
    for text in [
        "data class Use(val someClass: SomeClass)",
        "class Use(val someClass: SomeClass)",
        "val someClass = SomeClass()",
        "fun run(someClass: SomeClass) { }\nfun go() = run(someClass = SomeClass())",
        "@Service class Use(private val someClass: SomeClass)\nval use = Use(someClass = SomeClass())",
        "@Service class Use(private val someClass: SomeClass) { fun run() = x().apply { this.someClass = null } }",
        "@Service class Use(private val someClass: SomeClass) { fun run() = x().apply { someClass = null } }",
        "abstract class Use { abstract val someClass: SomeClass }",
    ] {
        assert_eq!(kept_in("b/Use.kt", &format!("{import}{text}"), &[]), ["someClass"], "{text}");
    }
    let test = format!("{import}class UseTest {{ @Autowired lateinit var someClass: SomeClass\n fun run() = someClass.run() }}");
    assert_eq!(kept_in("b/UseTest.kt", &test, &[]), [""; 0]);
}

#[test]
fn a_short_name_is_only_taken_for_the_type_where_it_is_said() {
    assert_renamed(
        &[
            ("a/Order.java", "package a;\n/** An Order, see {@link Order}. Order of things. */\nclass |Order { }"),
            (
                "a/Use.java",
                "package a;\nclass Use { void run(Order order, String sortOrder, int orderCount, OrderRepository orderRepository) { var order2 = find(); var order3 = 1; // Order\n order.run(orderCount, \"order\"); } }",
            ),
            ("a/Far.java", "package a;\nclass Far { void run() { var order = find(); } }"),
        ],
        "Purchase",
        &[
            "package a;\n/** An Order, see {@link Purchase}. Order of things. */\nclass Purchase { }",
            "package a;\nclass Use { void run(Purchase purchase, String sortOrder, int orderCount, OrderRepository orderRepository) { var order2 = find(); var order3 = 1; // Order\n purchase.run(orderCount, \"order\"); } }",
            "package a;\nclass Far { void run() { var order = find(); } }",
        ],
    );
}

#[test]
fn springs_names_of_the_class_follow() {
    assert_renamed(
        &[
            ("a/SomeClass.java", "package a;\n@Service\nclass |SomeClass { }"),
            (
                "b/Use.java",
                "package b;\nimport a.SomeClass;\nclass Use { @Qualifier(\"someClass\") private Object one; @PreAuthorize(\"@someClass.may(#id)\") void run() { context.getBean(\"someClass\"); log(\"someClass\"); Class.forName(\"a.SomeClass\"); } }",
            ),
            ("resources/config.xml", "<bean class=\"a.SomeClass\"/><bean class=\"a.SomeClassic\"/><x a=\"b.a.SomeClass\" b=\"a.SomeClass$Inner\"/>"),
            ("resources/META-INF/services/a.SomeClass", "c.Impl\n"),
        ],
        "Other",
        &[
            "package a;\n@Service\nclass Other { }",
            "package b;\nimport a.Other;\nclass Use { @Qualifier(\"other\") private Object one; @PreAuthorize(\"@other.may(#id)\") void run() { context.getBean(\"other\"); log(\"someClass\"); Class.forName(\"a.Other\"); } }",
            "<bean class=\"a.Other\"/><bean class=\"a.SomeClassic\"/><x a=\"b.a.SomeClass\" b=\"a.Other$Inner\"/>",
        ],
    );
}

#[test]
fn an_entity_is_renamed_in_queries_and_in_what_is_made_of_it() {
    let answer = assert_renamed(
        &[
            ("a/Order.java", "package a;\n@Entity\n@Table(name = \"orders\")\nclass |Order { }"),
            (
                "a/Orders.java",
                "package a;\nimport static a.QOrder.order;\ninterface Orders { @Query(\"select o from Order o join Order p order by o.Order\") Object all(); @Query(value = \"select * from Order\", nativeQuery = true) Object raw(); default void run() { em.createQuery(\"delete from Order\"); say(\"from Order\"); root.get(Order_.id); order.id.eq(1); QOrder.order.id.eq(1); } }",
            ),
        ],
        "Purchase",
        &[
            "package a;\n@Entity\n@Table(name = \"orders\")\nclass Purchase { }",
            "package a;\nimport static a.QPurchase.purchase;\ninterface Orders { @Query(\"select o from Purchase o join Purchase p order by o.Order\") Object all(); @Query(value = \"select * from Order\", nativeQuery = true) Object raw(); default void run() { em.createQuery(\"delete from Purchase\"); say(\"from Order\"); root.get(Purchase_.id); purchase.id.eq(1); QPurchase.purchase.id.eq(1); } }",
        ],
    );
    assert_eq!(answer.moved.len(), 1);
}

#[test]
fn a_kotlin_files_class_for_java_follows_its_file() {
    assert_renamed(
        &[
            ("a/SomeClass.kt", "package a\nclass |SomeClass\nfun make() = SomeClass()"),
            ("b/Use.java", "package b;\nimport a.SomeClassKt;\nclass Use { Object a = SomeClassKt.make(); }"),
        ],
        "Other",
        &["package a\nclass Other\nfun make() = Other()", "package b;\nimport a.OtherKt;\nclass Use { Object a = OtherKt.make(); }"],
    );
}

#[test]
fn an_unfinished_file_does_no_harm() {
    let text = "package b;\nimport a.SomeClass;\nclass Use { void run(SomeClass someClass { someClass. }";
    let (texts, _) = renamed_to(&[DECLARED, ("b/Use.java", text)], "Other");
    assert!(!texts[1].contains("SomeClass"), "{}", texts[1]);
}

/// Renames each type of the project in `FOXGARDEN_REAL_PROJECT` in turn, and
/// parses what comes of it: nothing may overlap, nor be left half renamed.
#[test]
#[ignore = "reads the project named in FOXGARDEN_REAL_PROJECT"]
fn every_type_of_a_real_project_can_be_renamed() {
    let root = PathBuf::from(std::env::var("FOXGARDEN_REAL_PROJECT").expect("a project"));
    let mut left = vec![root];
    let mut project = Vec::new();
    while let Some(folder) = left.pop() {
        for entry in std::fs::read_dir(folder).unwrap().flatten().map(|entry| entry.path()) {
            let name = entry.file_name().unwrap().to_string_lossy().to_string();
            if entry.is_dir() && !name.starts_with('.') && !matches!(name.as_str(), "build" | "target") {
                left.push(entry);
            } else if let Some(language) = [("java", JAVA), ("kt", KOTLIN)].into_iter().find(|(end, _)| name.ends_with(&format!(".{end}"))) {
                let text = std::fs::read_to_string(&entry).unwrap();
                project.push(ProjectSource { path: entry, language_id: Some(language.1), text });
            }
        }
    }
    let errors = |files: &[ProjectSource]| source::parsed(files).iter().filter(|source| source.tree.root_node().has_error()).count();
    let before = errors(&project);
    let mut renamed = 0;
    // A large one takes a second for each.
    for file in (0..project.len()).step_by(project.len() / 60 + 1) {
        let Some(name) = project[file].path.file_stem().map(|stem| stem.to_string_lossy().to_string()) else { continue };
        let text = &project[file].text;
        let is_declared = |at: &std::ops::Range<usize>| ["class ", "interface ", "enum ", "record ", "object "].iter().any(|word| text[..at.start].ends_with(word));
        let Some(byte) = source::whole_words(text, &name).find(is_declared).map(|at| at.start) else { continue };
        let started = std::time::Instant::now();
        let Some(answer) = rename_type(TypeRenameRequest { files: &project, file, byte, new_name: "ZzRenamedThing" }) else {
            println!("{name}: no type");
            continue;
        };
        let answer = answer.unwrap();
        let took = started.elapsed();
        let all: Vec<_> = answer.edits.iter().chain(answer.variables.iter().flat_map(|variables| &variables.edits)).collect();
        let after: Vec<ProjectSource> = project
            .iter()
            .map(|file| {
                let edits: Vec<SaveEdit> = all.iter().filter(|(path, _)| *path == file.path).flat_map(|(_, edits)| edits.clone()).collect();
                let text = apply_save_edits(&file.text, &edits).unwrap_or_else(|| panic!("{name}: {:?}: {edits:?}", file.path));
                ProjectSource { text, ..file.clone() }
            })
            .collect();
        assert_eq!(errors(&after), before, "{name}");
        let variables: Vec<String> = answer.variables.iter().map(|one| format!("{}>{}x{}", one.old_name, one.new_name, one.count)).collect();
        println!("{name}: {} files, {took:?}, {variables:?}, kept {:?}", answer.edits.len(), kept(&answer));
        let left = after.iter().flat_map(|file| source::whole_words(&file.text, &name).map(move |at| (file, at)));
        for (file, at) in left {
            let line = file.text[..at.start].rfind('\n').map_or(0, |at| at + 1);
            println!("    left in {}: {}", file.path.file_name().unwrap().to_string_lossy(), file.text[line..].lines().next().unwrap().trim());
        }
        renamed += 1;
    }
    assert!(renamed > 0);
}
