use super::*;

fn parse(language: tree_sitter::Language, source: &str) -> Tree {
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&language).expect("a bundled grammar must load");
    parser.parse(source, None).expect("parse")
}

fn java(source: &str) -> Tree {
    parse(tree_sitter_java::LANGUAGE.into(), source)
}

fn kotlin(source: &str) -> Tree {
    parse(tree_sitter_kotlin_ng::LANGUAGE.into(), source)
}

fn names(members: &[TypeMember]) -> Vec<&str> {
    members.iter().map(|m| m.name.as_str()).collect()
}

const JAVA_CLASS: &str = "class Foo extends Base {\n    private int x;\n    private static final int MAX = 1;\n    private void helper() {\n    }\n    public final void locked() {\n    }\n    public String run(int times) {\n        return null;\n    }\n}\n";

#[test]
fn java_inside_view_sees_every_member_fields_first() {
    let tree = java(JAVA_CLASS);
    let members = type_members(JAVA, &tree, JAVA_CLASS, "Foo", MemberView::Inside);
    assert_eq!(names(&members), ["x", "MAX", "helper", "locked", "run"]);
}

#[test]
fn java_outside_view_drops_statics_and_privates() {
    let tree = java(JAVA_CLASS);
    let members = type_members(JAVA, &tree, JAVA_CLASS, "Foo", MemberView::Outside);
    assert_eq!(names(&members), ["locked", "run"]);
}

#[test]
fn java_overridable_view_is_methods_only() {
    let tree = java(JAVA_CLASS);
    let members = type_members(JAVA, &tree, JAVA_CLASS, "Foo", MemberView::Overridable);
    assert_eq!(names(&members), ["run"]);
    assert_eq!(members[0].kind, MemberKind::Method);
    assert_eq!(members[0].type_text, "String");
    assert_eq!(members[0].params, [("int".to_string(), "times".to_string())]);
}

#[test]
fn a_final_field_is_read_only() {
    let source = "class Foo {\n    private final String name;\n    private int age;\n}\n";
    let tree = java(source);
    let members = type_members(JAVA, &tree, source, "Foo", MemberView::Inside);
    let read_only: Vec<(&str, bool)> = members.iter().map(|m| (m.name.as_str(), m.read_only)).collect();
    assert_eq!(read_only, [("name", true), ("age", false)]);
}

#[test]
fn java_receivers_resolve_this_super_and_variables() {
    let source = "class Foo extends Base {\n    private Bar bar;\n    void go(Baz baz) {\n        int here = 0;\n    }\n}\n";
    let tree = java(source);
    let byte = source.find("int here").unwrap();

    let this = receiver_type(JAVA, &tree, source, byte, "this").unwrap();
    assert_eq!((this.type_name.as_str(), this.view, this.in_this_file), ("Foo", MemberView::Inside, true));

    let sup = receiver_type(JAVA, &tree, source, byte, "super").unwrap();
    assert_eq!((sup.type_name.as_str(), sup.view, sup.in_this_file), ("Base", MemberView::Inherited, false));

    let field = receiver_type(JAVA, &tree, source, byte, "bar").unwrap();
    assert_eq!((field.type_name.as_str(), field.view), ("Bar", MemberView::Outside));

    let param = receiver_type(JAVA, &tree, source, byte, "baz").unwrap();
    assert_eq!(param.type_name, "Baz");

    assert_eq!(receiver_type(JAVA, &tree, source, byte, "nowhere"), None);
}

#[test]
fn super_without_a_supertype_resolves_to_nothing() {
    let source = "class Foo {\n    void go() {\n    }\n}\n";
    let tree = java(source);
    let byte = source.find("go").unwrap();
    assert_eq!(receiver_type(JAVA, &tree, source, byte, "super"), None);
}

#[test]
fn kotlin_receivers_resolve_like_javas() {
    let source = "class Foo : Base() {\n    fun run(param: Bar) {\n        val x = 0\n    }\n}\n";
    let tree = kotlin(source);
    let byte = source.find("val x").unwrap();

    assert_eq!(receiver_type(KOTLIN, &tree, source, byte, "this").unwrap().type_name, "Foo");
    assert_eq!(receiver_type(KOTLIN, &tree, source, byte, "super").unwrap().type_name, "Base");
    let param = receiver_type(KOTLIN, &tree, source, byte, "param").unwrap();
    assert_eq!((param.type_name.as_str(), param.view), ("Bar", MemberView::Outside));
}

/// The names `this.` lists where `needle` is in `source`.
fn kotlin_this_members(source: &str, needle: &str) -> Vec<String> {
    let tree = kotlin(source);
    let this = receiver_type(KOTLIN, &tree, source, source.find(needle).unwrap(), "this").unwrap();
    assert!(this.in_this_file);
    let members = type_members(KOTLIN, &tree, source, &this.type_name, this.view);
    members.into_iter().map(|m| m.name).collect()
}

#[test]
fn this_in_a_kotlin_companion_object_is_the_companion() {
    for companion in ["companion object", "companion object Factory", "private companion object : Base()"] {
        let source = format!(
            "class Foo(val id: Int) {{\n    fun run() {{ outside }}\n    {companion} {{\n        private val MAX = 1\n        fun create() {{ inside }}\n    }}\n}}\n"
        );
        assert_eq!(kotlin_this_members(&source, "inside"), ["MAX", "create"], "{companion}");
        assert_eq!(kotlin_this_members(&source, "outside"), ["id", "run"], "{companion}");
    }
}

#[test]
fn this_in_a_kotlin_object_expression_is_the_object() {
    let source = "class Foo {\n    fun run() {\n        listen(object : Base(argument), Other {\n            val count = 1\n            fun on() { val o = object { fun inner() { deepest } } ; inside }\n        })\n    }\n}\n";
    assert_eq!(kotlin_this_members(source, "inside"), ["count", "on"]);
    assert_eq!(kotlin_this_members(source, "deepest"), ["inner"]);
    assert_eq!(kotlin_this_members(source, "argument"), ["run"], "the object does not exist yet");

    let tree = kotlin(source);
    let super_at = |needle: &str| receiver_type(KOTLIN, &tree, source, source.find(needle).unwrap(), "super");
    assert_eq!(super_at("inside").unwrap().type_name, "Base");
    assert_eq!(super_at("deepest"), None);
}

#[test]
fn this_in_a_kotlin_enum_is_the_enum_or_the_entry() {
    let source = "enum class Color(val hex: Int) {\n    RED(1) {\n        fun only() { entry }\n    },\n    GREEN(2);\n\n    val label = \"\"\n    fun show() { whole }\n}\n";
    assert_eq!(kotlin_this_members(source, "entry"), ["only"]);
    assert_eq!(kotlin_this_members(source, "whole"), ["hex", "label", "show"]);
}

/// The type, view and place `receiver` resolves to where `needle` is.
fn kotlin_receiver(source: &str, needle: &str, receiver: &str) -> Option<(String, MemberView, bool)> {
    let tree = kotlin(source);
    let found = receiver_type(KOTLIN, &tree, source, source.find(needle).unwrap(), receiver)?;
    Some((found.type_name, found.view, found.in_this_file))
}

#[test]
fn this_in_a_kotlin_extension_is_what_it_extends() {
    for declaration in [
        "fun Foo.bar(): Int { inside }",
        "fun <T> Foo<T>.bar() { inside }",
        "fun a.b.Foo?.bar() { inside }",
        "fun (Foo).bar() { run { inside } }",
        "val Foo.bar: Int get() { inside }",
        "val bar = fun Foo.(): Int { inside }",
    ] {
        for (source, in_this_file) in [
            (declaration.to_string(), false),
            (format!("class Other {{\n    {declaration}\n}}\nclass Foo\n"), true),
        ] {
            let expected = ("Foo".to_string(), MemberView::Outside, in_this_file);
            assert_eq!(kotlin_receiver(&source, "inside", "this"), Some(expected), "{source}");
        }
    }
}

/// The return type is no receiver, and a type inside the function is nearer.
#[test]
fn this_in_other_kotlin_functions_is_not_a_type_they_mention() {
    let own = |source: &str| kotlin_receiver(source, "inside", "this").map(|(name, view, _)| (name, view));
    let foo = Some(("Foo".to_string(), MemberView::Inside));
    assert_eq!(own("class Foo { fun bar(): Bar { inside } }"), foo);
    assert_eq!(own("class Foo { val f = fun(): Bar { inside } }"), foo);
    assert_eq!(own("fun Bar.x() { class Foo { fun y() { inside } } }"), foo);
    assert_eq!(own("fun bar(): Bar { inside }"), None);
}

#[test]
fn a_kotlin_type_name_lists_what_it_has_without_a_value() {
    let source = "class Foo(val id: Int) {\n    fun run() {}\n    companion object {\n        const val MAX = 1\n        private val hidden = 2\n        fun create() = Foo(1)\n    }\n}\nenum class Color {\n    RED, GREEN;\n    fun show() {}\n    companion object {\n        fun any() = RED\n    }\n}\nobject Registry {\n    val size = 0\n    private fun hide() {}\n}\nclass Plain\nfun top(foo: Foo) { inside }\n";
    let tree = kotlin(source);
    let listed = |name: &str| {
        assert_eq!(kotlin_receiver(source, "inside", name), Some((name.to_string(), MemberView::Static, true)));
        names(&type_members(KOTLIN, &tree, source, name, MemberView::Static)).join(" ")
    };
    assert_eq!(listed("Foo"), "MAX create");
    assert_eq!(listed("Color"), "RED GREEN entries any values valueOf");
    assert_eq!(listed("Registry"), "size");
    assert_eq!(listed("Plain"), "");

    let foo = Some(("Foo".to_string(), MemberView::Outside, true));
    assert_eq!(kotlin_receiver(source, "inside", "foo"), foo, "a top-level function's parameter");
    assert_eq!(kotlin_receiver(source, "inside", "unknown"), None);
}

#[test]
fn a_java_type_name_lists_its_static_members() {
    let source = "class Foo {\n    static int count;\n    int own;\n    void run(Bar Shadow) { inside }\n}\n";
    let tree = java(source);
    let byte = source.find("inside").unwrap();
    let receiver = |name: &str| receiver_type(JAVA, &tree, source, byte, name).map(|r| (r.type_name, r.view, r.in_this_file));
    assert_eq!(receiver("Foo"), Some(("Foo".to_string(), MemberView::Static, true)));
    assert_eq!(receiver("Elsewhere"), Some(("Elsewhere".to_string(), MemberView::Static, false)));
    assert_eq!(receiver("Shadow"), Some(("Bar".to_string(), MemberView::Outside, false)));
    assert_eq!(names(&type_members(JAVA, &tree, source, "Foo", MemberView::Static)), ["count"]);
}

/// Outside any class there is an object to be in all the same.
#[test]
fn a_kotlin_object_expression_of_a_top_level_function_has_members() {
    let source = "fun make() = object : Runnable {\n    override fun run() { inside }\n}\n";
    assert_eq!(kotlin_this_members(source, "inside"), ["run"]);
}

#[test]
fn a_kotlin_variable_is_looked_up_from_the_inside_out() {
    let source = "class Foo(val repo: Repo, val own: Outer) {\n    fun run(param: Param) {\n        val o = object : Base {\n            val own: Inner = x\n            fun on(event: Event) { inside }\n        }\n    }\n    companion object {\n        val shared: Shared = x\n        fun create() { companion }\n    }\n}\n";
    let tree = kotlin(source);
    let type_at = |needle: &str, name: &str| {
        receiver_type(KOTLIN, &tree, source, source.rfind(needle).unwrap(), name).map(|r| r.type_name)
    };
    for (name, expected) in [("event", "Event"), ("own", "Inner"), ("param", "Param"), ("repo", "Repo")] {
        assert_eq!(type_at("inside", name).as_deref(), Some(expected), "{name}");
    }
    assert_eq!(type_at("companion }", "shared").as_deref(), Some("Shared"));
    assert_eq!(type_at("companion }", "repo"), None, "a companion has no instance around it");
}

#[test]
fn kotlin_outside_view_hides_private_functions_but_not_properties() {
    let source = "class Foo(val id: Int) {\n    var name: String = \"\"\n    fun run() {}\n    private fun hidden() {}\n}\n";
    let tree = kotlin(source);
    let outside = type_members(KOTLIN, &tree, source, "Foo", MemberView::Outside);
    assert_eq!(names(&outside), ["id", "name", "run"]);
    let inside = type_members(KOTLIN, &tree, source, "Foo", MemberView::Inside);
    assert_eq!(names(&inside), ["id", "name", "run", "hidden"]);
    assert!(type_members(KOTLIN, &tree, source, "Foo", MemberView::Overridable).is_empty());
}

#[test]
fn enclosing_type_names_where_generated_code_goes() {
    let source = "class Foo {\n    void run() {\n    }\n}\n";
    let tree = java(source);
    let declaration = enclosing_type(JAVA, &tree, source, source.find("run").unwrap()).unwrap();
    assert_eq!(declaration.name, "Foo");
    let byte = declaration.insertion_byte.unwrap();
    assert_eq!(&source[byte..byte + 1], "}");
}

#[test]
fn a_kotlin_class_without_a_body_has_nowhere_to_insert() {
    let source = "class Id(val value: Int)\n";
    let tree = kotlin(source);
    let declaration = enclosing_type(KOTLIN, &tree, source, source.find("value").unwrap()).unwrap();
    assert_eq!(declaration.name, "Id");
    assert_eq!(declaration.insertion_byte, None);

    let with_body = "class Foo {\n    fun run() {}\n}\n";
    let tree = kotlin(with_body);
    let declaration = enclosing_type(KOTLIN, &tree, with_body, with_body.find("run").unwrap()).unwrap();
    let byte = declaration.insertion_byte.unwrap();
    assert_eq!(&with_body[byte..byte + 1], "}");
}

#[test]
fn types_with_fields_are_javas_alone() {
    let source = "class Foo {\n    private int x;\n}\n";
    let tree = java(source);
    let types = types_with_fields(JAVA, &tree, source);
    assert_eq!(types.len(), 1);
    assert_eq!(types[0].declaration.name, "Foo");
    assert_eq!(names(&types[0].fields), ["x"]);

    let kotlin_source = "class Foo(val x: Int)\n";
    let tree = kotlin(kotlin_source);
    assert!(types_with_fields(KOTLIN, &tree, kotlin_source).is_empty());
}

#[test]
fn another_extensions_language_gets_no_answers() {
    let tree = java(JAVA_CLASS);
    assert_eq!(enclosing_type("python", &tree, JAVA_CLASS, 20), None);
    assert_eq!(supertype("python", &tree, JAVA_CLASS, "Foo"), None);
    assert!(type_members("python", &tree, JAVA_CLASS, "Foo", MemberView::Inside).is_empty());
    assert_eq!(receiver_type("python", &tree, JAVA_CLASS, 20, "this"), None);
    assert_eq!(receiver_type("python", &tree, JAVA_CLASS, 20, "Foo"), None);
}

/// The names `this.` lists where `needle` is in `source`.
fn java_this_members(source: &str, needle: &str) -> Vec<String> {
    let tree = java(source);
    let this = receiver_type(JAVA, &tree, source, source.find(needle).unwrap(), "this").unwrap();
    assert!(this.in_this_file);
    let members = type_members(JAVA, &tree, source, &this.type_name, this.view);
    members.into_iter().map(|m| m.name).collect()
}

fn java_super(source: &str, needle: &str) -> Option<String> {
    let tree = java(source);
    receiver_type(JAVA, &tree, source, source.find(needle).unwrap(), "super").map(|r| r.type_name)
}

#[test]
fn this_in_a_java_enum_is_the_enum_or_the_constant() {
    let source = "class Shop {\n    int stock;\n    enum Color implements Named {\n        RED(1) {\n            void only() { constant; }\n        }, GREEN(2);\n        private final int hex;\n        void show() { whole; }\n    }\n}\n";
    assert_eq!(java_this_members(source, "whole"), ["hex", "show"]);
    assert_eq!(java_this_members(source, "constant"), ["only"]);
    assert_eq!(java_super(source, "whole").as_deref(), Some("Named"));
    assert_eq!(java_super(source, "constant").as_deref(), Some("Color"));
}

#[test]
fn this_in_a_java_record_has_its_components_and_accessors() {
    let source = "record Point(int x, List<String> tags) implements Shape {\n    static int count;\n    public int x() { return 0; }\n    void show() { inside; }\n}\n";
    assert_eq!(java_this_members(source, "inside"), ["x", "tags", "count", "tags", "x", "show"]);
    assert_eq!(java_super(source, "inside").as_deref(), Some("Shape"));

    let tree = java(source);
    let outside = type_members(JAVA, &tree, source, "Point", MemberView::Outside);
    assert_eq!(names(&outside), ["tags", "x", "show"], "the components are private");
    assert!(outside.iter().all(|member| member.kind == MemberKind::Method));
    assert_eq!(outside[0].type_text, "List<String>");
}

#[test]
fn this_in_a_java_interface_is_the_interface() {
    let source = "class Shop { int stock; interface Base extends Root, Other { int K = 1; default void run() { inside; } } }\n";
    assert_eq!(java_this_members(source, "inside"), ["K", "run"]);
    assert_eq!(java_super(source, "inside").as_deref(), Some("Root"));
}

#[test]
fn this_in_a_java_anonymous_class_is_the_object() {
    let source = "class Foo {\n    void run() {\n        listen(new a.Base<String>(argument) {\n            int count;\n            void on() { inside; }\n        });\n    }\n}\n";
    assert_eq!(java_this_members(source, "inside"), ["count", "on"]);
    assert_eq!(java_this_members(source, "argument"), ["run"], "the object does not exist yet");
    assert_eq!(java_super(source, "inside").as_deref(), Some("Base"));
    assert_eq!(java_super(source, "argument"), None);
}

#[test]
fn a_java_variable_is_looked_up_from_the_inside_out() {
    let source = "class Foo {\n    Repo repo; Outer own;\n    void run(Param param) {\n        Local local = null;\n        listen(new Base() {\n            Inner own;\n            void other() { Hidden hidden = null; }\n            void on(Event event) { inside; }\n        });\n    }\n}\n";
    let tree = java(source);
    let type_of = |name: &str| receiver_type(JAVA, &tree, source, source.find("inside").unwrap(), name).map(|r| r.type_name);
    for (name, expected) in [("event", "Event"), ("own", "Inner"), ("param", "Param"), ("local", "Local"), ("repo", "Repo")] {
        assert_eq!(type_of(name).as_deref(), Some(expected), "{name}");
    }
    assert_eq!(type_of("hidden"), None, "another method's local");
}

#[test]
fn java_variables_of_every_kind_of_scope_resolve() {
    for (source, expected) in [
        ("record R(Foo it) { R { inside; } }", "Foo"),
        ("enum E { A; Foo it; void run() { inside; } }", "Foo"),
        ("enum E { it; void run() { inside; } }", "E"),
        ("interface I { Foo it = null; default void run() { inside; } }", "Foo"),
        ("class C { static { Foo it = null; inside; } }", "Foo"),
        ("class C { Bar it; void run() { for (Foo it : all) { inside; } } }", "Foo"),
        ("class C { Foo it; void run() { for (Bar it : all) { } inside; } }", "Foo"),
        ("class C { void run() { var it = new Foo(); inside; } }", "Foo"),
        ("class C { void run() { var it = new a.Foo.Builder<>(); inside; } }", "Foo.Builder"),
        ("class C { void run(a.Foo.Builder it) { inside; } }", "Foo.Builder"),
    ] {
        let tree = java(source);
        let found = receiver_type(JAVA, &tree, source, source.find("inside").unwrap(), "it").unwrap();
        assert_eq!((found.type_name.as_str(), found.view), (expected, MemberView::Outside), "{source}");
    }
}

/// What `written`, up to its last `.`, resolves to: the type, the name its
/// file goes by, the view, and whether it is in this file.
fn qualified(language_id: &str, source: &str, written: &str) -> Option<(String, String, MemberView, bool)> {
    let tree = if language_id == JAVA { java(source) } else { kotlin(source) };
    let byte = source.find(written).unwrap() + written.len() - 1;
    let receiver = written[..written.len() - 1].rsplit(['.', '@']).next().unwrap();
    let found = receiver_type(language_id, &tree, source, byte, receiver)?;
    Some((found.type_name, found.source_name, found.view, found.in_this_file))
}

#[test]
fn a_nested_type_is_found_through_the_types_before_it() {
    let source = "class Shop {\n    int stock;\n    class Item { void run() { Order.Line.x; a.b.Order.Line.Kind.x; Shop.Item.x; Shop.this.x; Shop.item.x; } }\n}\n";
    let resolved = |written: &str| qualified(JAVA, source, written);
    let answer = |name: &str, file: &str, view, here| Some((name.to_string(), file.to_string(), view, here));
    assert_eq!(resolved("Order.Line."), answer("Order.Line", "Order", MemberView::Static, false));
    assert_eq!(resolved("a.b.Order.Line.Kind."), answer("Order.Line.Kind", "Order", MemberView::Static, false));
    assert_eq!(resolved("Shop.Item."), answer("Shop.Item", "Shop", MemberView::Static, true));
    assert_eq!(resolved("Shop.this."), answer("Shop", "Shop", MemberView::Inside, true));
    assert_eq!(resolved("Shop.item."), None);
}

#[test]
fn a_label_after_this_names_the_kotlin_type_around() {
    let source = "class Shop {\n    val stock = 1\n    inner class Item { fun run() { this@Shop.x; Shop.Item.x } }\n}\n";
    let shop = ("Shop".to_string(), "Shop".to_string(), MemberView::Inside, true);
    assert_eq!(qualified(KOTLIN, source, "this@Shop."), Some(shop));
    let item = ("Shop.Item".to_string(), "Shop".to_string(), MemberView::Static, true);
    assert_eq!(qualified(KOTLIN, source, "Shop.Item."), Some(item));
}

/// `Loading` is declared twice, once in each sealed type.
#[test]
fn this_in_a_kotlin_nested_type_is_that_very_one() {
    let source = "sealed class A {\n    object Loading : A() {\n        val first = 1\n    }\n}\nsealed class B {\n    object Loading : B() {\n        val second = 1\n        fun run() { inside }\n    }\n}\n";
    assert_eq!(kotlin_this_members(source, "inside"), ["second", "run"]);
}

#[test]
fn a_type_name_lists_the_types_declared_in_it() {
    let source = "sealed interface State {\n    object Loading : State\n    class Done(val v: Int) : State\n    interface Part\n    enum class Kind { A }\n    private class Hidden\n    companion object { val first = 1 }\n}\n";
    let tree = kotlin(source);
    let members = type_members(KOTLIN, &tree, source, "State", MemberView::Static);
    assert_eq!(names(&members), ["first", "Loading", "Done", "Part", "Kind"]);
    let types: Vec<&str> = members.iter().filter(|m| m.kind == MemberKind::Type).map(|m| m.type_text.as_str()).collect();
    assert_eq!(types, ["object", "class", "interface", "class"]);

    let source = "class Foo { static int n; static class Builder {} }\n";
    let tree = java(source);
    let members = type_members(JAVA, &tree, source, "Foo", MemberView::Static);
    assert_eq!(names(&members), ["n", "Builder"]);
    assert_eq!((members[1].kind, members[1].type_text.as_str()), (MemberKind::Type, "class"));
    assert_eq!(names(&type_members(JAVA, &tree, source, "Foo", MemberView::Inside)), ["n"]);
}

/// What a type hands down: everything but its `private` members, and an
/// interface's static methods.
#[test]
fn the_inherited_view_leaves_out_what_a_subtype_does_not_get() {
    let tree = java(JAVA_CLASS);
    let members = type_members(JAVA, &tree, JAVA_CLASS, "Foo", MemberView::Inherited);
    assert_eq!(names(&members), ["locked", "run"]);

    let source = "class Base { static int n; static void of() {} }\ninterface I { int K = 1; static void of() {} void run(); }\n";
    let tree = java(source);
    assert_eq!(names(&type_members(JAVA, &tree, source, "Base", MemberView::Inherited)), ["n", "of"]);
    assert_eq!(names(&type_members(JAVA, &tree, source, "I", MemberView::Inherited)), ["K", "run"]);

    let source = "open class Base(private val a: Int, protected val b: Int) {\n    private fun hidden() {}\n    protected fun shown() {}\n}\n";
    let tree = kotlin(source);
    assert_eq!(names(&type_members(KOTLIN, &tree, source, "Base", MemberView::Inherited)), ["b", "shown"]);
}

#[test]
fn a_kotlin_enum_entry_extends_its_enum() {
    let source = "enum class Color {\n    RED {\n        fun only() { inside }\n    };\n\n    fun show() {}\n}\n";
    let expected = ("Color".to_string(), MemberView::Inherited, true);
    assert_eq!(kotlin_receiver(source, "inside", "super"), Some(expected));
}
