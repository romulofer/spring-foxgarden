//! What is expected here is what Lombok 1.18.48 itself was seen to compile.

use super::*;
use crate::fields::fields_in_type;
use crate::methods::{all_methods_in_type, methods_in_type, methods_of_a_value};
use crate::static_members::{nested_types, static_members};

use crate::lombok_members::names::singular_of;

fn parse(source: &str) -> Tree {
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&tree_sitter_java::LANGUAGE.into()).expect("a bundled grammar must load");
    parser.parse(source, None).expect("parse")
}

fn written(methods: Vec<MethodSignature>) -> Vec<String> {
    let parameters = |method: &MethodSignature| method.params.iter().map(|(of, _)| of.clone()).collect::<Vec<_>>().join(", ");
    methods.iter().map(|method| format!("{} {}({})", method.return_type, method.name, parameters(method))).collect()
}

/// Every method of `type_name`, in a file that imports all of Lombok's.
fn methods(type_name: &str, code: &str) -> Vec<String> {
    let source = format!("import lombok.*;\nimport lombok.experimental.*;\n{code}\n");
    written(all_methods_in_type(&parse(&source), &source, type_name))
}

#[test]
fn data_gives_every_field_a_getter_and_those_not_final_a_setter() {
    let code = "@Data class A { private String name; private final int size; static int count; String $skipped; int old[]; }";
    assert_eq!(
        methods("A", code),
        ["String getName()", "void setName(String)", "int getSize()", "int[] getOld()", "void setOld(int[])"]
    );
}

#[test]
fn accessors_are_named_as_lombok_does() {
    let code = "@Getter class A { boolean active; boolean isOpen; boolean issue; Boolean isReady; String uShape; String URL; boolean is; boolean is_z; }";
    assert_eq!(
        methods("A", code),
        [
            "boolean isActive()",
            "boolean isOpen()",
            "boolean isIssue()",
            "Boolean getIsReady()",
            "String getUShape()",
            "String getURL()",
            "boolean isIs()",
            "boolean is_z()"
        ]
    );
    assert_eq!(methods("A", "@Setter class A { boolean isOpen; }"), ["void setOpen(boolean)"]);
    assert_eq!(methods("A", "class A { @With boolean isOpen; }"), ["A withOpen(boolean)"]);
}

#[test]
fn an_annotation_on_a_field_says_more_than_the_one_on_its_type() {
    let code = "@Getter @Setter class A { @Getter(AccessLevel.NONE) int a; @Setter(value = AccessLevel.PRIVATE) int b; @Getter static int c; }";
    assert_eq!(methods("A", code), ["void setA(int)", "int getB()", "void setB(int)", "int getC()"]);
    let source = format!("import lombok.*;\n{code}");
    let of_a_value = written(methods_of_a_value(&parse(&source), &source, "A"));
    assert_eq!(of_a_value, ["void setA(int)", "int getB()"], "neither what is private nor what is static");
    assert_eq!(written(methods_in_type(&parse(&source), &source, "A")), of_a_value, "a subtype may override them");
}

#[test]
fn a_method_the_type_declares_keeps_lombok_from_adding_it() {
    let code = "@Data class A { boolean on; String b; String c; \
        boolean getOn() { return on; } String GETB() { return b; } void setB(int x, int y) { } private void setC(String c) { } }";
    let source = format!("import lombok.*;\n{code}");
    let of_a_value = written(methods_of_a_value(&parse(&source), &source, "A"));
    assert_eq!(
        of_a_value,
        ["boolean getOn()", "String GETB()", "void setB(int, int)", "void setOn(boolean)", "void setB(String)", "String getC()"]
    );
}

#[test]
fn accessors_change_the_names_and_what_a_setter_returns() {
    assert_eq!(
        methods("A", "@Data @Accessors(chain = true) class A<T> { String name; }"),
        ["String getName()", "A<T> setName(String)"]
    );
    assert_eq!(
        methods("A", "@Data @With @Accessors(fluent = true) class A { boolean isOn; }"),
        ["boolean isOn()", "A isOn(boolean)", "A withOn(boolean)"]
    );
    assert_eq!(
        methods("A", "@Getter @Accessors(prefix = {\"m\", \"f_\"}) class A { int mName; int f_age; int mother; }"),
        ["int getName()", "int getAge()"]
    );
    // The type around counts, and the field's own says what it says.
    let nested = "@Accessors(fluent = true) class A { static class B { @Setter @Accessors(chain = false) int a; } }";
    assert_eq!(methods("A.B", nested), ["void a(int)"]);
}

#[test]
fn a_value_has_private_final_fields() {
    let source = "import lombok.Value;\n@Value class A { String name; public int open; @NonFinal int changing; @PackagePrivate int near; static int count; }";
    let tree = parse(source);
    let seen = |include_private| -> Vec<(String, bool)> {
        let fields = fields_in_type(&tree, source, "A", true, include_private);
        fields.into_iter().map(|field| (field.name, field.is_final)).collect()
    };
    let named = |fields: &[(&str, bool)]| fields.iter().map(|(name, is_final)| (name.to_string(), *is_final)).collect::<Vec<_>>();
    assert_eq!(seen(true), named(&[("name", true), ("open", true), ("changing", false), ("near", true), ("count", false)]));
    assert_eq!(seen(false), named(&[("open", true), ("near", true), ("count", false)]));
}

#[test]
fn a_constructor_can_be_a_static_method() {
    let fields = "{ String a; final int b; final int c = 1; @NonNull String d; static int e; }";
    let of = |annotation: &str| {
        let found = methods("A", &format!("{annotation} class A {fields}"));
        found.into_iter().filter(|method| method.contains(" of(")).collect::<Vec<_>>()
    };
    assert_eq!(of("@Data(staticConstructor = \"of\")"), ["A of(int, String)"]);
    assert_eq!(of("@Value(staticConstructor = \"of\")"), ["A of(String, int, String)"]);
    assert_eq!(of("@AllArgsConstructor(staticName = \"of\")"), ["A of(String, int, String)"]);
    assert_eq!(of("@NoArgsConstructor(staticName = \"of\")"), ["A of()"]);
    assert_eq!(of("@RequiredArgsConstructor"), [""; 0]);
}

#[test]
fn a_builder_has_a_method_per_field() {
    let code = "@Builder(toBuilder = true) class A<T> { T name; int size = 1; final int fixed = 1; @Builder.Default final int preset = 1; static int count; }";
    assert_eq!(methods("A", code), ["ABuilder<T> builder()", "ABuilder<T> toBuilder()"]);
    assert_eq!(
        methods("A.ABuilder", code),
        ["ABuilder<T> name(T)", "ABuilder<T> size(int)", "ABuilder<T> preset(int)", "A<T> build()"]
    );
    let source = format!("import lombok.Builder;\n{code}");
    let tree = parse(&source);
    assert_eq!(written(static_members(&tree, &source, "A", false).1), ["ABuilder<T> builder()"]);
    assert_eq!(nested_types(&tree, &source, "A", false), [("ABuilder".to_string(), "class")]);
    assert_eq!(generated_type(&tree, &source, "A.ABuilder").as_deref(), Some("A.ABuilder"));
    assert_eq!(generated_type(&tree, &source, "A.Other"), None);
}

#[test]
fn a_builder_is_named_as_its_annotation_says() {
    let code = "@Builder(builderMethodName = \"make\", buildMethodName = \"done\", builderClassName = \"Maker\", setterPrefix = \"with\") class A { String name; }";
    assert_eq!(methods("A", code), ["Maker make()"]);
    assert_eq!(methods("A.Maker", code), ["Maker withName(String)", "A done()"]);
    assert_eq!(methods("A", "@Builder(builderMethodName = \"\") class A { }"), [""; 0]);
}

#[test]
fn a_builder_can_be_for_a_constructor_or_a_method() {
    let code = "class A { int own; @Builder A(String title) { } }";
    assert_eq!(methods("A.ABuilder", code), ["ABuilder title(String)", "A build()"]);
    let code = "class A { @Builder static List<String> gen(int count) { return null; } }";
    assert_eq!(methods("A", code), ["List<String> gen(int)", "ListBuilder builder()"]);
    assert_eq!(methods("A.ListBuilder", code), ["ListBuilder count(int)", "List<String> build()"]);
    assert_eq!(methods("A.ABuilder", "@Builder record A(String name) { }"), ["ABuilder name(String)", "A build()"]);
}

#[test]
fn a_builder_the_type_declares_gets_the_methods_it_lacks() {
    let code = "@Builder class A { String name; int size; static class ABuilder { ABuilder size(int a, int b) { return this; } } }";
    assert_eq!(methods("A.ABuilder", code), ["ABuilder size(int, int)", "ABuilder name(String)", "A build()"]);
    let source = format!("import lombok.Builder;\n{code}");
    assert_eq!(nested_types(&parse(&source), &source, "A", false).len(), 1);
}

#[test]
fn a_singular_field_is_given_one_at_a_time_or_all_at_once() {
    let code = "@Builder class A { @Singular List<String> names; @Singular(\"entry\") Map<String, Integer> table; }";
    assert_eq!(
        methods("A.ABuilder", code),
        [
            "ABuilder name(String)",
            "ABuilder names(Collection<? extends String>)",
            "ABuilder clearNames()",
            "ABuilder entry(String, Integer)",
            "ABuilder table(Map<? extends String, ? extends Integer>)",
            "ABuilder clearTable()",
            "A build()"
        ]
    );
}

#[test]
fn english_plurals_have_the_singular_lombok_gives_them() {
    for (plural, singular) in [
        ("items", "item"),
        ("properties", "property"),
        ("addresses", "address"),
        ("orderStatuses", "orderStatus"),
        ("boxes", "box"),
        ("caches", "cach"),
        ("databases", "database"),
        ("grandchildren", "grandchild"),
        ("salesMen", "salesMan"),
        ("archives", "archive"),
        ("mapLeaves", "mapLeaf"),
        ("URLs", "URL"),
    ] {
        assert_eq!(singular_of(plural).as_deref(), Some(singular), "{plural}");
    }
    for unknown in ["news", "series", "wives", "status", "address", "specimen", "data", "s", ""] {
        assert_eq!(singular_of(unknown), None, "{unknown}");
    }
}

/// The constants and the methods `type_name` has by its name alone.
fn statics(type_name: &str, code: &str) -> (Vec<String>, Vec<String>) {
    let source = format!("import lombok.*;\nimport lombok.experimental.*;\n{code}\n");
    let (fields, methods) = static_members(&parse(&source), &source, type_name, false);
    (fields.into_iter().map(|field| format!("{} {}", field.java_type, field.name)).collect(), written(methods))
}

fn nested(type_name: &str, code: &str) -> Vec<(String, &'static str)> {
    let source = format!("import lombok.*;\nimport lombok.experimental.*;\n{code}\n");
    nested_types(&parse(&source), &source, type_name, false)
}

#[test]
fn the_names_of_the_fields_are_constants_of_a_type_of_their_own() {
    let fields = "{ String name; final int fin = 1; transient int tr; static int count; String $skipped; @FieldNameConstants.Exclude int out; @FieldNameConstants.Include static int in; }";
    let code = format!("@FieldNameConstants class A {fields}");
    assert_eq!(statics("A.Fields", &code), (vec!["String name".into(), "String fin".into(), "String tr".into(), "String in".into()], vec![]));
    assert_eq!(nested("A", &code), [("Fields".to_string(), "class")]);
    let code = format!("@FieldNameConstants(onlyExplicitlyIncluded = true) class A {fields}");
    assert_eq!(statics("A.Fields", &code).0, ["String in"]);
    assert_eq!(statics("A.Fields", "@FieldNameConstants record A(String one, int two) { }").0, ["String one", "String two"]);
    assert_eq!(statics("A.Fields", "@FieldNameConstants enum A { X, Y; int shade; }").0, ["String shade"]);

    let code = "@FieldNameConstants(asEnum = true, innerTypeName = \"Names\") class A { String name; int size; }";
    let (constants, methods) = statics("A.Names", code);
    assert_eq!(constants, ["Names name", "Names size"]);
    assert_eq!(methods, ["Names[] values()", "Names valueOf(String)"]);
    assert_eq!(nested("A", code), [("Names".to_string(), "enum")]);
    assert_eq!(statics("A.Fields", code), (vec![], vec![]));

    let hidden = "@FieldNameConstants(level = AccessLevel.PRIVATE) class A { int a; }";
    assert_eq!(nested("A", hidden), [], "a private type is its own class's alone");
    assert_eq!(statics("A.Fields", hidden).0, ["String a"]);
    assert_eq!(nested("A", "@FieldNameConstants(level = AccessLevel.NONE) class A { int a; }"), []);
}

#[test]
fn a_type_declared_for_the_names_gets_those_it_lacks() {
    let code = "@FieldNameConstants class A { String a; String b; static class Fields { static final Object a = 1; } }";
    assert_eq!(statics("A.Fields", code).0, ["Object a", "String b"]);
    assert_eq!(nested("A", code).len(), 1);
}

#[test]
fn a_super_builder_extends_the_superclasss() {
    let extended = |type_name: &str, code: &str| {
        let source = format!("import lombok.experimental.*;\n{code}\n");
        let found = extended_builder(&parse(&source), &source, type_name)?;
        Some((found.owner, found.superclass, found.class_name))
    };
    let names = |owner: &str, superclass: &str, class_name: &str| Some((owner.to_string(), superclass.to_string(), class_name.to_string()));
    let code = "class Out { @SuperBuilder static class A extends shop.Base<String> { int a; } @SuperBuilder static class B { int b; } }";
    assert_eq!(extended("Out.A.ABuilder", code), names("Out.A", "shop.Base", "BaseBuilder"));
    assert_eq!(extended("Out.B.BBuilder", code), None);
    assert_eq!(extended("Out.A", code), None);
    // `@Builder` leaves the superclass's fields out.
    assert_eq!(extended("A.ABuilder", "import lombok.Builder;\n@Builder class A extends Base { int a; }"), None);
}

#[test]
fn a_delegate_is_named_by_its_annotation_or_by_its_own_type() {
    let of = |body: &str| {
        let source = format!("import lombok.experimental.Delegate;\nclass A {{ {body} }}\n");
        let tree = parse(&source);
        let all = delegates(&tree, &source, JAVA_TYPES.find(&tree, &source, "A").unwrap()).into_iter();
        all.map(|found| [vec![found.written], found.excluded].concat().join(" but ")).collect::<Vec<_>>()
    };
    assert_eq!(of("@Delegate private final List<String> names = null; int other;"), ["List<String>"]);
    assert_eq!(of("@Delegate Store store() { return null; }"), ["Store"]);
    assert_eq!(of("@Delegate(types = Collection.class) List<String> names;"), ["Collection"]);
    assert_eq!(of("@Delegate(types = {Runnable.class, shop.Store.class}, excludes = Names.class) Object all;"), ["Runnable but Names", "shop.Store but Names"]);
    assert_eq!(of("@Delegate(excludes = {Names.class, A.B.class}) Store store;"), ["Store but Names but A.B"]);
    assert_eq!(of("@Delegate static Store store;"), [""; 0]);
}

#[test]
fn a_utility_class_has_only_static_members() {
    let source = "import lombok.experimental.UtilityClass;\n@UtilityClass class A { int count; private int hidden; int twice(int x) { return x; } }";
    let (fields, methods) = static_members(&parse(source), source, "A", false);
    assert_eq!(fields.iter().map(|field| field.name.as_str()).collect::<Vec<_>>(), ["count"]);
    assert_eq!(written(methods), ["int twice(int)"]);
}

#[test]
fn only_lomboks_annotations_count() {
    let getters = |header: &str| {
        let source = format!("{header} class A {{ int a; }}");
        written(all_methods_in_type(&parse(&source), &source, "A")).len()
    };
    assert_eq!(getters("import lombok.Value;\n@Value"), 1);
    assert_eq!(getters("import lombok.*;\n@Value"), 1);
    assert_eq!(getters("@lombok.Value"), 1);
    assert_eq!(getters("@Value"), 0);
    // The one imported by its name.
    assert_eq!(getters("import lombok.*;\nimport org.springframework.beans.factory.annotation.Value;\n@Value"), 0);
    assert_eq!(getters("import lombok.Data;\nimport com.example.Value;\n@Value"), 0);
}

/// Every keystroke leaves a file like these.
#[test]
fn unfinished_code_is_no_problem() {
    let source = "import lombok.*;\nimport lombok.experimental.*;\n@Data @Accessors(prefix = {\"m\", ) @Builder(builderClassName = ) class Aé<T { @Singular List< names; @Getter( int é = ; @Builder A( }\n@Singular(\n@FieldNameConstants(innerTypeName = ) @SuperBuilder class B extends { @Delegate(types = {A.class, ) int b; @Delegate(types = ) A a; }";
    for end in (0..=source.len()).filter(|end| source.is_char_boundary(*end)) {
        let typed = &source[..end];
        let tree = parse(typed);
        for type_name in ["Aé", "Aé.AéBuilder", "A", "B", "B.BBuilder", "B.Fields", ".", ""] {
            all_methods_in_type(&tree, typed, type_name);
            static_members(&tree, typed, type_name, false);
            nested_types(&tree, typed, type_name, false);
            extended_builder(&tree, typed, type_name);
            field_name_constants(&tree, typed, type_name);
            if let Some(type_node) = JAVA_TYPES.find(&tree, typed, type_name) {
                delegates(&tree, typed, type_node);
            }
            fields_in_type(&tree, typed, type_name, true, true);
        }
    }
}

#[test]
fn a_logging_annotation_adds_a_log_to_the_class_itself() {
    let log = |code: &str| {
        let source = format!("import lombok.extern.slf4j.Slf4j;\nimport lombok.extern.java.*;\n{code}\n");
        let fields = fields_in_type(&parse(&source), &source, "A", true, true);
        fields.into_iter().find(|field| field.name == "log").map(|field| field.java_type)
    };
    assert_eq!(log("@Slf4j class A { }").as_deref(), Some("org.slf4j.Logger"));
    assert_eq!(log("@Log class A { }").as_deref(), Some("java.util.logging.Logger"));
    assert_eq!(log("@Slf4j class A { int log; }").as_deref(), Some("int"));
    let others = "import shop.Slf4j;\nimport lombok.Data;\n@Slf4j class A { }\n";
    assert!(fields_in_type(&parse(others), others, "A", true, true).is_empty(), "not Lombok's");
    let source = "@lombok.extern.slf4j.Slf4j class A { }\n";
    assert!(fields_in_type(&parse(source), source, "A", false, false).is_empty(), "it is private");
}

#[test]
fn the_projects_settings_change_the_names() {
    let config = "lombok.accessors.chain = true\nlombok.accessors.prefix += m\nlombok.getter.noIsPrefix = true\nlombok.log.fieldName = logger\nlombok.builder.className = Make*\nlombok.fieldDefaults.defaultPrivate = true\n";
    crate::lombok_config::with_config(config, || {
        assert_eq!(methods("A", "@Data class A { boolean mOpen; }"), ["boolean getOpen()", "A setOpen(boolean)"]);
        // What the source says comes first.
        assert_eq!(methods("A", "@Getter @Accessors(prefix = \"f\") class A { int fSize; int mOther; }"), ["int getSize()"]);
        assert!(methods("A", "@Builder class A { int size; }").iter().any(|method| method == "MakeA builder()"));
        let source = "import lombok.extern.slf4j.Slf4j;\n@Slf4j class A { int size; public int open; }";
        let names = |fields: Vec<FieldInfo>| fields.into_iter().map(|field| field.name).collect::<Vec<_>>();
        assert_eq!(names(fields_in_type(&parse(source), source, "A", true, true)), ["size", "open", "logger"]);
        assert_eq!(names(fields_in_type(&parse(source), source, "A", false, false)), ["open"]);
    });
    assert_eq!(methods("A", "@Getter class A { boolean open; }"), ["boolean isOpen()"]);
}
