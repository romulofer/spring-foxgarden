use std::cell::RefCell;
use std::collections::HashMap;

use super::*;
use crate::told_this_test::with_this_told;
use crate::receiver_chain::is_identifier_char;

fn parse(language: tree_sitter::Language, source: &str) -> Tree {
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&language).expect("a bundled grammar must load");
    parser.parse(source, None).expect("parse")
}

fn java(source: &str) -> Tree {
    parse(tree_sitter_java::LANGUAGE.into(), source)
}

fn kotlin(source: &str) -> Tree {
    parse(crate::kotlin_grammar::LANGUAGE.into(), source)
}

fn parsed(language_id: &str, source: &str) -> Tree {
    if language_id == JAVA { java(source) } else { kotlin(source) }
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

    // No variable, so a member `Foo` may inherit.
    let unknown = receiver_type(JAVA, &tree, source, byte, "nowhere").unwrap();
    assert_eq!((unknown.type_name.as_str(), unknown.steps.len()), ("Foo", 1));
    assert_eq!(member_type(JAVA, &tree, source, "Foo", &unknown.steps[0]), None);
}

#[test]
fn super_without_a_supertype_is_object() {
    let source = "class Foo {\n    void go() {\n    }\n}\n";
    let tree = java(source);
    let byte = source.find("go").unwrap();
    let object = receiver_type(JAVA, &tree, source, byte, "super").unwrap();
    assert_eq!((object.library_names, object.view), (vec!["java.lang.Object".to_string()], MemberView::Inherited));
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
    assert_eq!(super_at("deepest").unwrap().library_names, ["java.lang.Object"]);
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
    let found = with_this_told(KOTLIN, &tree, source, found).pop()?;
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
            let name = if declaration.contains("Foo<T>") { "Foo<T>" } else { "Foo" };
            let expected = (name.to_string(), MemberView::Outside, in_this_file);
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
    // It may be a property that another file declares outside of a type.
    let unknown = receiver_type(KOTLIN, &tree, source, source.rfind("inside").unwrap(), "unknown").unwrap();
    assert_eq!(unknown.type_name, "");
    assert!(matches!(&unknown.steps[..], [step] if step.name == "unknown" && step.is_unqualified));
}

#[test]
fn a_java_type_name_lists_its_static_members() {
    let source = "class Foo {\n    static int count;\n    int own;\n    void run(Bar Shadow) { inside }\n}\n";
    let tree = java(source);
    let byte = source.find("inside").unwrap();
    let receiver = |name: &str| receiver_type(JAVA, &tree, source, byte, name).map(|r| (r.type_name, r.view, r.in_this_file));
    assert_eq!(receiver("Foo"), Some(("Foo".to_string(), MemberView::StaticWithInherited, true)));
    assert_eq!(receiver("Elsewhere"), Some(("Elsewhere".to_string(), MemberView::StaticWithInherited, false)));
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
        let found = receiver_type(KOTLIN, &tree, source, source.rfind(needle).unwrap(), name)?;
        // The type around may have it from one it extends, and comes first.
        let found = found.each().pop()?;
        // One with steps left was not found as a variable.
        found.steps.is_empty().then_some(found.type_name)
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
    assert_eq!(java_super(source, "constant").as_deref(), Some("Shop.Color"));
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
    assert_eq!(java_super(source, "inside").as_deref(), Some("Base<java.lang.String>"));
    assert_eq!(java_super(source, "argument").as_deref(), Some("Object"));
}

#[test]
fn a_java_variable_is_looked_up_from_the_inside_out() {
    let source = "class Foo {\n    Repo repo; Outer own;\n    void run(Param param) {\n        Local local = null;\n        listen(new Base() {\n            Inner own;\n            void other() { Hidden hidden = null; }\n            void on(Event event) { inside; }\n        });\n    }\n}\n";
    let tree = java(source);
    let type_of = |name: &str| {
        let found = receiver_type(JAVA, &tree, source, source.find("inside").unwrap(), name)?;
        // One with steps left was not found as a variable.
        found.steps.is_empty().then_some(found.type_name)
    };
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

/// What `written`, up to its last `.`, resolves to in this file, its members
/// followed: the type, the name its file goes by, the view, and whether it is
/// in this file. The members that are not in it stay on the type's name.
fn qualified(language_id: &str, source: &str, written: &str) -> Option<(String, String, MemberView, bool)> {
    let tree = if language_id == JAVA { java(source) } else { kotlin(source) };
    let byte = source.rfind(written).unwrap() + written.len() - 1;
    let receiver = written[..written.len() - 1].rsplit(|c: char| !is_identifier_char(c)).next().unwrap();
    let found = receiver_type(language_id, &tree, source, byte, receiver)?;
    let found = follow_all(language_id, &tree, source, found)?;
    Some((found.type_name, found.source_name, found.view, found.in_this_file))
}

/// `found` with its members followed.
fn follow_all(language_id: &str, tree: &Tree, source: &str, found: ReceiverType) -> Option<ReceiverType> {
    Followed { language_id, tree, source, functions: RefCell::default() }.follow(found)
}

/// Follows what is told as the editor does, in one source.
struct Followed<'a> {
    language_id: &'a str,
    tree: &'a Tree,
    source: &'a str,
    /// What `this` is in each function, asked for once.
    functions: RefCell<HashMap<usize, Option<ReceiverType>>>,
}

impl Followed<'_> {
    fn follow(&self, found: ReceiverType) -> Option<ReceiverType> {
        let mut all = found.each();
        let last = all.pop()?;
        // One that is not in this file is not known to have the members.
        let first = all.into_iter().filter_map(|found| self.follow_one(found)).find(|found| found.in_this_file);
        first.or_else(|| self.follow_one(last))
    }

    fn this_in(&self, at: usize) -> Option<ReceiverType> {
        if let Some(known) = self.functions.borrow().get(&at) {
            return known.clone();
        }
        self.functions.borrow_mut().insert(at, None);
        let told = this_in_function(self.language_id, self.tree, self.source, at).and_then(|this| self.follow(this));
        self.functions.borrow_mut().insert(at, told.clone());
        told
    }

    fn follow_one(&self, mut found: ReceiverType) -> Option<ReceiverType> {
        while !found.steps.is_empty() {
            let mut step = found.steps.remove(0);
            step.returns = step.returns.and_then(|returns| self.follow(*returns)).map(Box::new);
            let rest = std::mem::take(&mut found.steps);
            let member_type = |found: &ReceiverType| member_type(self.language_id, self.tree, self.source, &found.type_name, &step);
            if let StepKind::This { at } = step.kind {
                found = self.this_in(at)?;
            } else if let StepKind::LambdaParameter(parameter) = &step.kind {
                let told = member_type(&found).filter(|_| found.in_this_file);
                match told.and_then(|told| self.follow(told)) {
                    Some(told) => found = told,
                    None => found.steps = parameter.otherwise.clone()?,
                }
            } else if found.in_this_file {
                found = member_type(&found)?;
                if found.otherwise.is_some() {
                    found = self.follow(found)?;
                }
            } else {
                found.type_name = format!("{}.{}", found.type_name, step.name);
            }
            found.steps.extend(rest);
        }
        Some(found)
    }
}

/// The name of the type `written` resolves to.
fn followed(language_id: &str, source: &str, written: &str) -> Option<String> {
    qualified(language_id, source, written).map(|(name, ..)| name)
}

#[test]
fn a_nested_type_is_found_through_the_types_before_it() {
    let source = "class Shop {\n    int stock;\n    class Item { void run() { Order.Line.x; a.b.Order.Line.Kind.x; Shop.Item.x; Shop.this.x; Shop.item.x; } }\n}\n";
    let resolved = |written: &str| qualified(JAVA, source, written);
    let answer = |name: &str, file: &str, view, here| Some((name.to_string(), file.to_string(), view, here));
    assert_eq!(resolved("Order.Line."), answer("Order.Line", "Order", MemberView::StaticWithInherited, false));
    assert_eq!(resolved("a.b.Order.Line.Kind."), answer("Order.Line.Kind", "Order", MemberView::StaticWithInherited, false));
    assert_eq!(resolved("Shop.Item."), answer("Shop.Item", "Shop", MemberView::StaticWithInherited, true));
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

const JAVA_CHAINS: &str = "import static com.example.Paint.MATTE;\nimport com.example.Crate.Lid;\nclass Shop {\n    enum Color { RED; Shade shade; }\n    static class Shade { Shop owner() { return null; } Shade[] all; }\n    Color color;\n    Lid lid;\n    Shade find(int id) { return null; }\n    Color find(int id, String name) { return null; }\n    Shade mix(int a) { return null; }\n    Color mix(String a) { return null; }\n    class Item {\n        Shop shop;\n        void run(Object any) {\n            RUN\n        }\n    }\n}\n";

#[test]
fn a_java_receiver_is_followed_through_its_members() {
    for (written, expected) in [
        ("shop.color.", Some("Shop.Color")),
        ("this.shop.color.shade.", Some("Shop.Shade")),
        ("Color.RED.", Some("Shop.Color")),
        ("Shop.Color.RED.shade.owner().", Some("Shop")),
        ("Shop.this.color.", Some("Shop.Color")),
        ("shop.find(1).", Some("Shop.Shade")),
        ("shop.find(1, \"a\").", Some("Shop.Color")),
        ("shop.find().", None),
        ("shop.mix(1).", None),
        ("shop.color().", None),
        // No file is called that.
        ("shop.color.shade.all.", Some("Array<Shop.Shade>")),
        ("shop.nothing.", None),
        ("new Shop().color.", Some("Shop.Color")),
        ("new com.example.Shop.Shade().owner().", Some("Shop")),
        ("((Shop) any).color.", Some("Shop.Color")),
        ("(any).", Some("Object")),
        ("(shop.color).shade.", Some("Shop.Shade")),
    ] {
        let source = JAVA_CHAINS.replace("RUN", &format!("{written}x;"));
        assert_eq!(followed(JAVA, &source, written).as_deref(), expected, "{written}");
    }
}

/// The types are in other files, so the steps are left to whoever reads those.
#[test]
fn what_is_imported_by_its_own_name_is_looked_for_in_the_outer_types_file() {
    let source = JAVA_CHAINS.replace("RUN", "shop.lid.x; Lid.OPEN.x; MATTE.x;");
    let (name, file, view, here) = qualified(JAVA, &source, "shop.lid.").unwrap();
    assert_eq!((name.as_str(), file.as_str(), view, here), ("Crate.Lid", "Crate", MemberView::Outside, false));
    assert_eq!(followed(JAVA, &source, "Lid.OPEN.").as_deref(), Some("Crate.Lid.OPEN"));
    assert_eq!(followed(JAVA, &source, "MATTE.").as_deref(), Some("Paint.MATTE"));
}

#[test]
fn a_kotlin_receiver_is_followed_through_its_members() {
    let source = "class Shop(val color: Color?) {\n    enum class Color {\n        RED;\n        val shade = Shade()\n    }\n    class Shade {\n        fun owner(): Shop = TODO()\n    }\n    object Main {\n        val shop = Shop(null)\n    }\n    val unknown = compute()\n    fun find(id: Int): Shade? = null\n    companion object { val first = Shade() }\n}\nclass Item(val shop: Shop) {\n    fun run(any: Any) {\n        RUN\n    }\n}\n";
    for (written, expected) in [
        ("shop.color?.", Some("Shop.Color")),
        ("shop.color!!.shade.", Some("Shop.Shade")),
        ("Shop.Color.RED.", Some("Shop.Color")),
        ("Shop.Main.shop.", Some("Shop")),
        ("Shop.first.owner().", Some("Shop")),
        ("this.shop.find(1)?.", Some("Shop.Shade")),
        ("this@Item.shop.", Some("Shop")),
        ("Shop(null).color.", Some("Shop.Color")),
        ("Shop.Shade().", Some("Shop.Shade")),
        ("(any as Shop).color.", Some("Shop.Color")),
        ("shop.unknown.", None),
        ("run(1).", Some("Unit")),
    ] {
        let source = source.replace("RUN", &format!("{written}x"));
        assert_eq!(followed(KOTLIN, &source, written).as_deref(), expected, "{written}");
    }
}

/// Each type's own `Builder`, not the first one of the file.
#[test]
fn a_members_type_is_the_one_nearest_to_it() {
    let source = "class Order {\n    static class Builder { }\n    static class Line {\n        static class Builder { }\n        static Builder start() { return null; }\n    }\n    static Builder start() { return null; }\n    void run() { Order.start().x; Line.start().x; }\n}\n";
    assert_eq!(followed(JAVA, source, "Order.start().").as_deref(), Some("Order.Builder"));
    assert_eq!(followed(JAVA, source, "Line.start().").as_deref(), Some("Order.Line.Builder"));
}

/// It may be one a supertype hands down.
#[test]
fn a_name_the_file_does_not_declare_is_a_member_of_this() {
    let source = "class Shop extends Base {\n    void run() { stock.count().x; }\n}\n";
    let tree = java(source);
    let found = receiver_type(JAVA, &tree, source, source.find(".x").unwrap(), "").unwrap();
    assert_eq!((found.type_name.as_str(), found.view), ("Shop", MemberView::Inside));
    let steps: Vec<_> = found.steps.iter().map(|step| (step.name.as_str(), step.arguments)).collect();
    assert_eq!(steps, [("stock", None), ("count", Some(0))]);
}

#[test]
fn a_java_variable_without_a_type_has_its_values() {
    let shop = "class Shop {\n    Color color;\n    Shop next;\n    Shop find(int id) { return null; }\n    enum Color { RED }\n    void run(Object any) {\n        BODY\n    }\n}\n";
    for (body, expected) in [
        ("var x = find(1); x.y;", Some("Shop")),
        ("var x = this.next.color; x.y;", Some("Shop.Color")),
        ("var a = next; var x = a.find(2); x.color.y;", Some("Shop.Color")),
        ("var x = (Shop) any; x.y;", Some("Shop")),
        ("var next = next.color; next.y;", Some("Shop.Color")),
        ("var x = Color.RED; x.y;", Some("Shop.Color")),
        ("var x = 1 + find(1); x.y;", None),
        ("var x = \"a\"; x.y;", Some("String")),
        ("var x = 1 + \"a\"; x.y;", Some("String")),
        ("var x = 2L; x.y;", Some("long")),
        ("var x = !any; x.y;", Some("boolean")),
        ("var x = Shop.class; x.y;", Some("Class<Shop>")),
        ("var x = new Shop[3]; x.y;", Some("Array<Shop>")),
        ("var x = new Shop[3][]; x.y;", Some("Array<Array<Shop>>")),
        ("var x = any == null ? null : next; x.y;", Some("Shop")),
        ("var x = any == null ? this.next : next; x.y;", None),
        ("var x = any == null ? next : color; x.y;", None),
        ("var x = x.next; x.y;", None),
        ("for (var x : any) { x.y; }", Some("Object.iterator.next")),
    ] {
        let source = shop.replace("BODY", body);
        let written = &body[body[..body.find(".y").unwrap()].rfind(' ').unwrap() + 1..body.find(".y").unwrap() + 1];
        assert_eq!(followed(JAVA, &source, written).as_deref(), expected, "{body}");
    }
}

#[test]
fn java_patterns_resources_and_catches_declare_variables() {
    for (body, expected) in [
        ("if (any instanceof Shop x) { x.y; }", "Shop"),
        ("if (any instanceof final Shop x && x.y) { }", "Shop"),
        ("switch (any) { case Shop x -> x.y; }", "Shop"),
        ("if (any instanceof Pair(Shop x, int b)) { x.y; }", "Shop"),
        ("try (Shop x = open()) { x.y; }", "Shop"),
        ("try (var x = new Shop()) { x.y; }", "Shop"),
        ("try { } catch (Other x) { } catch (final Shop x) { x.y; }", "Shop"),
    ] {
        let source = format!("class Shop {{\n    void run(Object any) {{\n        {body}\n    }}\n}}\n");
        let byte = source.find(".y").unwrap();
        let found = receiver_type(JAVA, &java(&source), &source, byte, "x").unwrap();
        assert_eq!((found.type_name.as_str(), found.steps.len()), (expected, 0), "{body}");
    }
}

#[test]
fn a_kotlin_variable_without_a_type_has_its_values() {
    let shop = "class Shop(val color: Color?) {\n    enum class Color { RED }\n    val own = color\n    val loop = pool\n    val pool = loop\n    val sum = 1 + 2\n    fun find(id: Int): Shop? = null\n    fun first() = find(1)\n    fun run(any: Any) {\n        BODY\n    }\n}\n";
    for (body, expected) in [
        ("val x = find(1)\n        x.y", Some("Shop")),
        ("val x = find(1) ?: return\n        x.y", Some("Shop")),
        ("val x = find(1)!!\n        x.color.y", Some("Shop.Color")),
        ("val x = any as Shop\n        x.y", Some("Shop")),
        ("val x = Shop(null).own\n        x.y", Some("Shop.Color")),
        ("this.first().own.y", Some("Shop.Color")),
        ("val own = own\n        own.y", Some("Shop.Color")),
        ("loop.y", None),
        ("sum.y", Some("Int.plus")),
        ("val x = 1 + 2\n        x.y", Some("Int.plus")),
        ("val x = any == 2\n        x.y", Some("Boolean")),
        ("val x = any is Shop\n        x.y", Some("Boolean")),
        ("val x = Shop::class.java\n        x.y", Some("Class<Shop>")),
        ("val x = Shop::class\n        x.y", Some("KClass<Shop>")),
        ("val x = if (any == 1) find(1) else null\n        x.y", Some("Shop")),
        ("val x = if (any == 1) { run(2); color } else { color }\n        x.y", Some("Shop.Color")),
        ("val x = if (any == 1) color else this\n        x.y", None),
    ] {
        let source = shop.replace("BODY", body);
        let end = body.find(".y").unwrap();
        let start = body[..end].rfind(char::is_whitespace).map_or(0, |blank| blank + 1);
        assert_eq!(followed(KOTLIN, &source, &body[start..=end]).as_deref(), expected, "{body}");
    }
}

/// What `body`, put in place of `BODY`, has before its `.y`.
fn followed_in(language_id: &str, source: &str, body: &str) -> Option<String> {
    let end = body.find(".y").unwrap();
    let start = body[..end].rfind(|c: char| c.is_whitespace() || "({".contains(c)).map_or(0, |blank| blank + 1);
    followed(language_id, &source.replace("BODY", body), &body[start..=end])
}

#[test]
fn java_loop_and_lambda_variables_are_what_the_collection_holds() {
    let shop = "import java.util.stream.Stream;\nclass Shop {\n    List<Shop> shops;\n    Map<String, ? extends Color> colors;\n    Shop[] all;\n    Color color;\n    Optional<Shop> next() { return null; }\n    Stream<Shop> stream() { return null; }\n    enum Color { RED }\n    void run(Object any) {\n        BODY\n    }\n}\n";
    for (body, expected) in [
        ("for (var x : shops) { x.y; }", Some("Shop")),
        ("for (var x : all) { x.y; }", Some("Shop")),
        ("for (var x : colors.values()) { x.y; }", Some("Shop.Color")),
        ("for (var x : colors.entrySet()) { x.getValue().y; }", Some("Shop.Color")),
        ("for (Color x : any) { x.y; }", Some("Shop.Color")),
        ("shops.forEach(x -> x.y);", Some("Shop")),
        ("shops.forEach((Color x) -> x.y);", Some("Shop.Color")),
        ("shops.forEach((var x) -> x.y);", Some("Shop")),
        ("shops.stream().filter(x -> true).map(x -> x.color.y);", Some("Shop.Color")),
        ("shops.sort((a, b) -> b.y);", Some("Shop")),
        ("colors.forEach((name, x) -> { x.y; });", Some("Shop.Color")),
        ("next().ifPresent(x -> x.y);", Some("Shop")),
        ("next().map(a -> { a.shops.forEach(x -> x.color.y); });", Some("Shop.Color")),
        ("stream().findFirst().get().y;", Some("Shop")),
        ("run(x -> x.y);", None),
        ("Callback x = color -> color.y;", None),
        ("shops.get(0).y;", Some("Shop")),
        ("all[0].y;", Some("Shop")),
        ("var x = all[0]; x.color.y;", Some("Shop.Color")),
        ("var x = new ArrayList<Shop>(); x.get(0).y;", Some("Shop")),
        ("((List<Shop>) any).get(0).y;", Some("Shop")),
    ] {
        assert_eq!(followed_in(JAVA, shop, body).as_deref(), expected, "{body}");
    }
}

#[test]
fn kotlin_loop_and_lambda_variables_are_what_the_collection_holds() {
    let shop = "class Shop(val shops: List<Shop>?, val colors: Map<String, Color>, val color: Color) {\n    enum class Color { RED }\n    val later by lazy {\n        val other = shops\n        other\n    }\n    val given get() = color\n    val block: Shop\n        get() { return this }\n    val made by lazy { mutableListOf<Shop>() }\n    fun run(any: Any) {\n        BODY\n    }\n}\n";
    for (body, expected) in [
        ("for (x in shops) { x.y }", Some("Shop")),
        ("for (x: Color in any) { x.y }", Some("Shop.Color")),
        ("for ((a, x) in colors) { x.y }", Some("Shop.Color")),
        ("for (shops in shops.first().shops) { shops.y }", Some("Shop")),
        ("shops?.forEach { it.y }", Some("Shop")),
        ("shops.forEach { x -> x.y }", Some("Shop")),
        ("shops.map({ x -> x.y })", Some("Shop")),
        ("shops.map { x: Color -> x.y }", Some("Shop.Color")),
        ("shops.filter { true }.sortedBy { it.color.y }", Some("Shop.Color")),
        ("shops.fold(1) { a, x -> x.y }", Some("Shop")),
        ("shops.fold(1) { a, x -> a.y }", None),
        ("shops.forEachIndexed { i, x -> x.y }", Some("Shop")),
        ("colors.forEach { (a, x) -> x.y }", Some("Shop.Color")),
        ("colors.forEach { it.value.y }", Some("Shop.Color")),
        ("color.let { it.y }", Some("Shop.Color")),
        ("shops.forEach { run { it.y } }", Some("Shop")),
        ("shops.forEach { other { it.y } }", None),
        ("shops.forEach { val x = it.color\n x.y }", Some("Shop.Color")),
        ("shops.forEach { colors.values.forEach { it.y } }", Some("Shop.Color")),
        ("shops[0].y", Some("Shop")),
        ("colors[\"a]\"]!!.y", Some("Shop.Color")),
        ("later.first().y", Some("Shop")),
        ("given.y", Some("Shop.Color")),
        ("made.first().y", Some("Shop")),
        ("val x = ArrayList<Shop>(1)\n        x.first().y", Some("Shop")),
        ("val x = mutableListOf<Shop>()\n        x.first().y", Some("Shop")),
        ("val (a, x) = Shop(null, any, any)\n        x.values.first().y", Some("Shop.Color")),
    ] {
        assert_eq!(followed_in(KOTLIN, shop, body).as_deref(), expected, "{body}");
    }
}

#[test]
fn a_java_chain_goes_on_with_what_a_lambda_returns() {
    let shop = "import java.util.stream.Stream;\nclass Shop {\n    List<Shop> shops;\n    Map<String, Color> colors;\n    Color color;\n    Optional<Shop> next() { return null; }\n    Color toColor(Shop shop) { return null; }\n    static Color of(Shop shop) { return null; }\n    enum Color { RED;\n        Shop owner;\n    }\n    record Painted(Shop shop) { }\n    void run(Object any) {\n        BODY\n    }\n}\n";
    for (body, expected) in [
        ("shops.stream().map(a->a.color).findFirst().get().y;", Some("Shop.Color")),
        ("shops.stream().map(a->{return\ta.color;}).toList().get(0).y;", Some("Shop.Color")),
        ("shops.stream().map(Shop::next).y;", Some("Stream<Optional<Shop>>")),
        ("shops.stream().map(Shop::next).flatMap(Optional::stream).y;", Some("Stream<?>")),
        ("shops.stream().map(this::toColor).findFirst().get().y;", Some("Shop.Color")),
        ("shops.stream().map(Shop::of).findFirst().get().y;", Some("Shop.Color")),
        ("shops.stream().map(Painted::new).findFirst().get().shop().y;", Some("Shop")),
        ("shops.stream().map(a->new\tPainted(a)).findFirst().get().y;", Some("Shop.Painted")),
        ("shops.stream().flatMap(a->a.shops.stream()).findFirst().get().y;", Some("Shop")),
        ("shops.stream().map(a->a.color).filter(x -> x.y);", Some("Shop.Color")),
        ("shops.stream().map(a->a.color).map(b->b.owner).findAny().get().y;", Some("Shop")),
        ("next().map(a->a.color).get().y;", Some("Shop.Color")),
        ("next().map(a->\"a\").get().y;", Some("String")),
        ("next().map(a->1).y;", Some("Optional<java.lang.Integer>")),
        ("shops.stream().map(any).findFirst().get().y;", None),
        ("shops.stream().map(a->a.color).collect(Collectors.toList()).get(0).y;", Some("Shop.Color")),
        ("shops.stream().collect(Collectors.toSet()).y;", Some("Set<Shop>")),
        ("shops.stream().collect(Collectors.groupingBy(a->a.color)).y;", Some("Map<Shop.Color, List<Shop>>")),
        ("shops.stream().collect(Collectors.groupingBy(x -> x.color.y));", Some("Shop.Color")),
        ("shops.stream().collect(Collectors.toMap(a->a.color,Function.identity())).y;", Some("Map<Shop.Color, Shop>")),
        ("shops.stream().collect(Collectors.toMap(a->1,a->a.color)).y;", Some("Map<java.lang.Integer, Shop.Color>")),
        ("shops.stream().collect(Collectors.joining()).y;", Some("String")),
        ("shops.stream().collect(Collectors.groupingBy(a->a.color, Collectors.toSet())).y;", Some("Map<Shop.Color, Set<Shop>>")),
        ("shops.stream().collect(Collectors.groupingBy(a->1, Collectors.mapping(a->a.color, Collectors.toList()))).y;", Some("Map<java.lang.Integer, List<Shop.Color>>")),
        ("shops.stream().collect(Collectors.groupingBy(a->a.color, Collectors.counting())).y;", Some("Map<Shop.Color, java.lang.Long>")),
        ("shops.stream().collect(Collectors.filtering(a->true, Collectors.toSet())).y;", Some("Set<Shop>")),
        ("shops.stream().collect(Collectors.collectingAndThen(Collectors.toList(), Collections::unmodifiableList)).y;", Some("List<Shop>")),
        ("shops.stream().collect(Collectors.collectingAndThen(Collectors.toList(), List::copyOf)).y;", Some("List<Shop>")),
        ("shops.stream().collect(Collectors.collectingAndThen(Collectors.toList(), x -> x.y));", Some("List<Shop>")),
        ("shops.stream().collect(Collectors.collectingAndThen(Collectors.toList(), a -> a.get(0))).y;", Some("Shop")),
        ("shops.stream().collect(Collectors.collectingAndThen(Collectors.toList(), Painted::new)).y;", Some("Shop.Painted")),
        ("shops.stream().collect(Collectors.collectingAndThen(Collectors.maxBy(any), Optional::get)).y;", Some("Shop")),
        ("shops.stream().collect(Collectors.groupingBy(a->a.color, Collectors.collectingAndThen(Collectors.toSet(), x -> x.y)));", Some("Set<Shop>")),
        ("shops.stream().collect(Collectors.mapping(a->a.color, Collectors.collectingAndThen(Collectors.toList(), x -> x.y)));", Some("List<Shop.Color>")),
        ("shops.stream().collect(Collectors.mapping(a->a.color, Collectors.groupingBy(x -> x.y)));", Some("Shop.Color")),
        ("shops.stream().collect(Collectors.teeing(Collectors.counting(), Collectors.toList(), (n, x) -> x.y));", Some("List<Shop>")),
        ("shops.stream().collect(Collectors.teeing(Collectors.counting(), Collectors.toList(), (n, a) -> a.get(0))).y;", Some("Shop")),
        ("shops.stream().collect(Collectors.teeing(a, b, c)).y;", None),
        ("shops.stream().map(a -> { if (x) { return null; } return a.color; }).findFirst().get().y;", Some("Shop.Color")),
        ("var x = switch (a) { case 1 -> next(); default -> throw new Error(); }; x.y;", Some("Optional<Shop>")),
        ("Shop[] all = null; all.clone()[0].y;", Some("Shop")),
        ("var x = shops.stream().map(a -> a.color).toList(); x.get(0).y;", Some("Shop.Color")),
    ] {
        assert_eq!(followed_in(JAVA, shop, body).as_deref(), expected, "{body}");
    }
}

#[test]
fn a_kotlin_chain_goes_on_with_what_a_lambda_returns() {
    let shop = "class Shop(val shops: List<Shop>?, val color: Color) {\n    enum class Color { RED }\n    class Painted(val shop: Shop)\n    val palette = shops.map { it.color }\n    fun toColor(shop: Shop): Color = shop.color\n    fun go(any: Any) {\n        BODY\n    }\n}\n";
    for (body, expected) in [
        ("shops.map{it.color}.first().y", Some("Shop.Color")),
        ("shops.map{a->a.color}.first().y", Some("Shop.Color")),
        ("shops.map{1;it.color}.first().y", Some("Shop.Color")),
        ("shops.map{Painted(it)}.first().shop.y", Some("Shop")),
        ("shops.map(Shop::color).first().y", Some("Shop.Color")),
        ("shops.map(::toColor).first().y", Some("Shop.Color")),
        ("shops.map(this::toColor).first().y", Some("Shop.Color")),
        ("shops.map(::Painted).first().shop.y", Some("Shop")),
        ("shops.map{it.color}.forEach { it.y }", Some("Shop.Color")),
        ("shops.map{it.color}[0].y", Some("Shop.Color")),
        ("shops.flatMap{it.shops}.first().y", Some("Shop")),
        ("shops.groupBy{it.color}.y", Some("Map<Shop.Color, List<Shop>>")),
        ("shops.associateWith{it.color}.values.first().y", Some("Shop.Color")),
        ("shops.map{}.first().y", None),
        ("palette.first().y", Some("Shop.Color")),
        // Whatever they are called on.
        ("any.let{color}.y", Some("Shop.Color")),
        ("\"a\".let{color}.y", Some("Shop.Color")),
        ("color.also{print(it)}.y", Some("Shop.Color")),
        ("color.takeIf{true}?.y", Some("Shop.Color")),
        ("shops.first().run{color}.y", Some("Shop.Color")),
        ("run{color}.y", Some("Shop.Color")),
        ("with(any){color}.y", Some("Shop.Color")),
        ("runBlocking{shops.first()}.color.y", Some("Shop.Color")),
        ("val x = shops.first().let { it.color }\n        x.y", Some("Shop.Color")),
    ] {
        assert_eq!(followed_in(KOTLIN, shop, body).as_deref(), expected, "{body}");
    }
}

#[test]
fn this_in_a_kotlin_lambda_is_what_its_function_makes_it() {
    let shop = "class Shop(val color: Color, val next: Shop) {\n    class Color(val shade: Shade, val color: Shop)\n    class Shade\n    fun find(): Shop = next\n    fun go(any: Any) {\n        BODY\n    }\n}\n";
    for (body, expected) in [
        ("color.apply { this.y }", Some("Shop.Color")),
        ("color.apply { this.shade.y }", Some("Shop.Shade")),
        ("color.apply { shade.y }", Some("Shop.Shade")),
        ("color.run { shade.y }", Some("Shop.Shade")),
        ("with(color) { shade.y }", Some("Shop.Shade")),
        ("with(next.color) { shade.y }", Some("Shop.Shade")),
        ("Color(any, any).apply { this.y }", Some("Shop.Color")),
        ("color.apply { any.forEach { shade.y } }", Some("Shop.Shade")),
        ("color.apply { shade.apply { this.y } }", Some("Shop.Shade")),
        ("color.apply { find().y }", Some("Shop")),
        ("color.apply { this@Shop.y }", Some("Shop")),
        ("color.also { this.y }", Some("Shop")),
        ("run { this.y }", Some("Shop")),
        ("any.map { it }.apply { find().y }", Some("Shop")),
        ("color.run{shade}.y", Some("Shop.Shade")),
        ("with(color){shade}.y", Some("Shop.Shade")),
        ("val x = object : Any() {\n fun a() { this.y }\n }", Some("object_literal")),
    ] {
        let found = followed_in(KOTLIN, shop, body);
        assert_eq!(found.as_deref().map(|found| found.split('@').next().unwrap()), expected, "{body}");
    }
}

/// What the function that a lambda is given to makes of `this`, and what a name
/// written alone is a member of there.
#[test]
fn this_in_a_kotlin_lambda_is_what_the_projects_function_gives_it() {
    let shop = "class Shop(val color: Color, val box: Box<Color>) {\n    class Color(val shade: Shade)\n    class Shade {\n        val dark = Shop()\n        fun tone(by: Color.() -> Unit) { }\n    }\n    class Box<T> {\n        fun open(by: T.(Int) -> Unit) { }\n        fun <R> make(first: R, by: (R.() -> Unit)?) { }\n        suspend fun wait(by: suspend T.() -> Unit) { }\n    }\n    fun paint(by: Shade.() -> Unit) { }\n    fun plain(by: (Shade) -> Unit) { }\n    fun paint(name: String, by: Color.() -> Unit) { }\n    fun find(): Shop = this\n    fun go() {\n        BODY\n    }\n}\n";
    for (body, expected) in [
        ("paint { this.y }", Some("Shop.Shade")),
        ("paint { this.dark.y }", Some("Shop")),
        ("paint { dark.y }", Some("Shop")),
        ("paint(\"a\") { this.y }", Some("Shop.Color")),
        ("paint(\"a\") { shade.y }", Some("Shop.Shade")),
        ("paint({ this.y })", Some("Shop.Shade")),
        ("paint { find().y }", Some("Shop")),
        ("plain { this.y }", Some("Shop")),
        ("plain { find().y }", Some("Shop")),
        ("unknown { this.y }", Some("Shop")),
        ("unknown { color.y }", Some("Shop.Color")),
        ("box.open { this.y }", Some("Shop.Color")),
        ("box.open { n -> shade.y }", Some("Shop.Shade")),
        ("box.wait { this.y }", Some("Shop.Color")),
        ("box.make<Shade>(any) { this.y }", Some("Shop.Shade")),
        // One in another.
        ("paint { tone { this.y } }", Some("Shop.Color")),
        ("paint { tone { shade.y } }", Some("Shop.Shade")),
        ("paint { tone { dark.y } }", Some("Shop")),
        ("paint { plain { this.y } }", Some("Shop.Shade")),
        ("paint { listOf(1).forEach { dark.y } }", Some("Shop")),
        ("paint { color.apply { this.y } }", Some("Shop.Color")),
        ("paint { this@Shop.y }", Some("Shop")),
        // From an object made in place, and what is around it.
        ("val x = object : Any() {\n fun a() { paint { find().y } }\n }", Some("Shop")),
        ("paint {\n val x = object : Any() {\n fun a() { dark.y }\n }\n }", Some("Shop")),
        ("paint {\n val x = object : Any() {\n fun a() { this.dark.y }\n }\n }", None),
    ] {
        let found = followed_in(KOTLIN, shop, body);
        assert_eq!(found.as_deref(), expected, "{body}");
    }
}

/// `http { }` calls the `invoke` of a value, unless a function has its name.
#[test]
fn a_value_called_with_a_lambda_is_invoked() {
    let shop = "class Shop(val http: Http) {\n    class Http {\n        operator fun invoke(by: Dsl.() -> Unit) { }\n    }\n    class Dsl(val color: Color) {\n        fun both(by: Dsl.() -> Unit) { }\n    }\n    class Color(val shade: Shade)\n    class Shade\n    fun both(by: Color.() -> Unit) { }\n    fun go(own: Http, both: Http, any: Any) {\n        BODY\n    }\n}\n";
    for (body, expected) in [
        ("http { this.y }", Some("Shop.Dsl")),
        ("own { color.y }", Some("Shop.Color")),
        ("own { color.shade.y }", Some("Shop.Shade")),
        ("val it = own\n it { this.y }", Some("Shop.Dsl")),
        ("both { this.y }", Some("Shop.Color")),
        ("own { both { this.y } }", Some("Shop.Dsl")),
        ("any { this.y }", Some("Shop")),
    ] {
        assert_eq!(followed_in(KOTLIN, shop, body).as_deref(), expected, "{body}");
    }
}

/// `this@label` is what it is in the lambda given to that function.
#[test]
fn this_with_a_label_is_what_it_is_there() {
    let shop = "class Shop(val color: Color) {\n    class Color(val shade: Shade)\n    class Shade\n    fun paint(by: Color.() -> Unit) { }\n    fun dark(by: Shade.() -> Unit) { }\n    fun Shade.mix() { BODY }\n}\n";
    for (body, expected) in [
        ("paint { dark { this@paint.y } }", Some("Shop.Color")),
        ("paint { dark { this@paint.shade.y } }", Some("Shop.Shade")),
        ("paint { dark { this@dark.y } }", Some("Shop.Shade")),
        ("paint { color.apply { this@mix.y } }", Some("Shop.Shade")),
        ("color.apply { dark { this@apply.y } }", Some("Shop.Color")),
        ("paint outer@{ dark { this@outer.y } }", Some("Shop.Color")),
        ("paint { this@Shop.color.y }", Some("Shop.Color")),
    ] {
        assert_eq!(followed_in(KOTLIN, shop, body).as_deref(), expected, "{body}");
    }
}

/// `size` in `with(box) { size }` is the box's, though the type around has one.
#[test]
fn a_property_of_a_lambdas_this_comes_before_one_of_the_type_around() {
    let shop = "class Shop(val color: Color, val box: Box) {\n    val size = Color()\n    class Box(val size: Shade) { fun edit(by: Shade.() -> Unit) { } }\n    class Color\n    class Shade\n    fun enter(by: Box.() -> Unit) { }\n    fun plain(by: () -> Unit) { }\n    fun Box.shown() { SHOWN }\n    fun go(own: Color) {\n        BODY\n    }\n}\n";
    for (body, expected) in [
        ("size.y", "Shop.Color"),
        ("with(box) { size.y }", "Shop.Shade"),
        ("enter { size.y }", "Shop.Shade"),
        ("enter { color.y }", "Shop.Color"),
        ("enter { edit { size.y } }", "Shop.Shade"),
        ("plain { size.y }", "Shop.Color"),
        ("val size = own\n enter { size.y }", "Shop.Color"),
    ] {
        assert_eq!(followed_in(KOTLIN, shop, body).as_deref(), Some(expected), "{body}");
    }
    assert_eq!(followed_in(KOTLIN, &shop.replace("BODY", "").replace("SHOWN", "BODY"), "size.y").as_deref(), Some("Shop.Shade"));
}

/// Each function is one of what the lambda around it makes `this`.
#[test]
fn a_lambda_deep_in_others_is_told() {
    let shop = "class Shop {\n    class A { fun b(by: B.() -> Unit) { } }\n    class B { fun a(by: A.() -> Unit) { } }\n    fun a(by: A.() -> Unit) { }\n    fun go() { BODY }\n}\n";
    let body = format!("{}this.y{}", "a { b { ".repeat(10), " } }".repeat(10));
    assert_eq!(followed_in(KOTLIN, shop, &body).as_deref(), Some("Shop.B"));
}

/// Each may be given to a function of any of those around it.
#[test]
fn many_lambdas_in_each_other_are_given_up() {
    for (open, name) in [("a { ", "color"), ("a.b { ", "color"), ("a(1) { ", "this")] {
        let source = format!("class Shop(val color: Color) {{\n    fun run() {{ {}{name}.y{} }}\n}}\nclass Color\n", open.repeat(40), " }".repeat(40));
        let started = std::time::Instant::now();
        let tree = kotlin(&source);
        let found = receiver_type(KOTLIN, &tree, &source, source.rfind(".y").unwrap(), name).expect("the type around is one of them");
        let count = found.clone().each().len();
        assert!(count <= 64, "{open} {count}");
        assert!(started.elapsed().as_secs() < 5, "{open} {:?}", started.elapsed());
        let expected = if name == "this" { "Shop" } else { "Color" };
        assert_eq!(follow_all(KOTLIN, &tree, &source, found).map(|found| found.type_name).as_deref(), Some(expected), "{open}");
    }
}

/// A lambda's value is read again for each one after it.
#[test]
fn a_long_chain_of_lambdas_is_given_up() {
    let source = format!("class Shop(val shops: List<Shop>) {{\n    val a = shops{}.y\n}}\n", ".map{it.shops.first()}".repeat(40));
    let byte = source.rfind(".y").unwrap();
    let started = std::time::Instant::now();
    receiver_type(KOTLIN, &kotlin(&source), &source, byte, "");
    assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
}

/// The repository itself declares neither.
#[test]
fn a_repository_gives_the_entity_it_is_written_with() {
    let import = "import org.springframework.data.jpa.repository.JpaRepository;\n";
    let step = |name: &str| MemberStep { arguments: Some(1), ..call(name) };
    let java_source = format!("{import}interface Orders extends JpaRepository<Order, Long> {{ }}\n");
    let kotlin_source = format!("{import}interface Orders : Named, JpaRepository<Order, Long>\n");
    for (language_id, source, tree) in
        [(JAVA, &java_source, java(&java_source)), (KOTLIN, &kotlin_source, kotlin(&kotlin_source))]
    {
        let found = |name| member_type(language_id, &tree, source, "Orders", &step(name)).map(|found| found.type_name);
        assert_eq!(found("findById").as_deref(), Some("Optional<Order>"));
        assert_eq!(found("save").as_deref(), Some("Order"));
        assert_eq!(found("unknown"), None);
    }
}

/// `Order` of a project's own `List<Order>` is not told by its name.
#[test]
fn a_type_of_the_file_named_like_a_librarys_is_its_own() {
    let source = "class Shop {\n    List<Shop> shops;\n    static class List<T> { Shop owner; }\n    void run() {\n        BODY\n    }\n}\n";
    assert_eq!(followed_in(JAVA, source, "shops.y").as_deref(), Some("Shop.List<Shop>"));
    assert_eq!(followed_in(JAVA, source, "shops.owner.y").as_deref(), Some("Shop"));
    assert_eq!(followed_in(JAVA, source, "shops.get(0).y"), None);
}

#[test]
fn a_java_receiver_is_followed_through_what_lombok_adds() {
    let source = "import lombok.*;\nimport java.util.List;\nclass Shop {\n    List<Order> orders;\n    @Data @Builder static class Order { private Customer customer; @Singular private List<Line> lines; }\n    @Value static class Customer { Line first; }\n    static class Line { }\n    void run(Order order, Order.OrderBuilder builder) {\n        BODY\n    }\n}\n";
    for (body, expected) in [
        ("order.getCustomer().y", Some("Shop.Customer")),
        ("order.getCustomer().getFirst().y", Some("Shop.Line")),
        ("order.setCustomer(null).y", Some("void")),
        ("Order.builder().y", Some("Shop.Order.OrderBuilder")),
        ("new Order.OrderBuilder().y", Some("Shop.Order.OrderBuilder")),
        ("builder.y", Some("Shop.Order.OrderBuilder")),
        ("Order.builder().customer(null).line(null).y", Some("Shop.Order.OrderBuilder")),
        ("Order.builder().customer(null).build().y", Some("Shop.Order")),
        ("Order.builder().build().getCustomer().y", Some("Shop.Customer")),
        ("orders.stream().map(Order::getCustomer).findFirst().get().y", Some("Shop.Customer")),
        ("orders.forEach(o -> o.getLines().get(0).y)", Some("Shop.Line")),
        ("val customer = order.getCustomer(); customer.y", Some("Shop.Customer")),
        ("for (val line : order.getLines()) { line.y }", Some("Shop.Line")),
        ("order.getNothing().y", None),
    ] {
        assert_eq!(followed_in(JAVA, source, body).as_deref(), expected, "{body}");
    }
}

#[test]
fn a_java_receiver_is_followed_through_more_of_lombok() {
    let source = "import lombok.experimental.*;\nimport java.util.List;\nclass Shop {\n    @FieldNameConstants(asEnum = true) static class Order { @Delegate List<Line> lines; }\n    static class Line { }\n    static class Shape<S extends Shape<S>> { S shade() { return null; } Line line() { return null; } }\n    void run(Order order) {\n        BODY\n    }\n}\n";
    for (body, expected) in [
        ("order.get(0).y", Some("Shop.Line")),
        ("for (var line : order.lines) { line.y }", Some("Shop.Line")),
        ("Order.Fields.y", Some("Shop.Order.Fields")),
        ("Order.Fields.lines.y", Some("Shop.Order.Fields")),
        ("Order.Fields.valueOf(null).y", Some("Shop.Order.Fields")),
        ("Order.Other.y", None),
    ] {
        assert_eq!(followed_in(JAVA, source, body).as_deref(), expected, "{body}");
    }
}

#[test]
fn a_method_that_returns_its_receiver_says_so() {
    let source = "import lombok.experimental.SuperBuilder;\n@SuperBuilder class A extends Base { int a; }\nclass Shape<T, S extends Shape<T, S>> { S shade() { return null; } T of() { return null; } Shape<T, S> plain() { return null; } }\n";
    let tree = java(source);
    let returns_itself = |type_name: &str, name: &str, arguments: usize| {
        let step = MemberStep { arguments: Some(arguments), ..call(name) };
        member_type(JAVA, &tree, source, type_name, &step).map(|found| found.is_the_receivers)
    };
    assert_eq!(returns_itself("A.ABuilder", "a", 1), Some(true));
    assert_eq!(returns_itself("A.ABuilder", "build", 0), Some(false));
    assert_eq!(returns_itself("Shape", "shade", 0), Some(true));
    assert_eq!(returns_itself("Shape", "of", 0), Some(false));
    assert_eq!(returns_itself("Shape", "plain", 0), Some(false));
}

/// The names a library may know the type of `body`'s `HERE` by, and the steps
/// left to it.
fn library_names(language_id: &str, source: &str, receiver: &str) -> (Vec<String>, usize) {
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
    let supertypes = super::supertypes(KOTLIN, &kotlin(source), source, "Color");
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

#[test]
fn a_java_array_has_a_length() {
    let source = "class Shop { Shop[] shops; }\n";
    let members = type_members(JAVA, &java(source), source, "Array<Shop>", MemberView::Outside);
    let told: Vec<(&str, &str)> = members.iter().map(|member| (member.name.as_str(), member.type_text.as_str())).collect();
    assert_eq!(told, [("length", "int"), ("clone", "Shop[]")]);
}

#[test]
fn a_list_of_members_shows_types_without_their_packages() {
    use fg_extension::Extension;

    let source = "@lombok.extern.slf4j.Slf4j class Shop { java.util.List<java.time.LocalDate> days() { return null; } }\n";
    let told = |view| -> Vec<(String, String)> {
        let members = crate::SpringExtension.type_members(JAVA, JAVA, &java(source), source, "Shop", view).into_iter();
        members.map(|member| (member.name, member.type_text)).collect()
    };
    let named = |name: &str, type_text: &str| (name.to_string(), type_text.to_string());
    assert_eq!(told(MemberView::Inside), [named("log", "Logger"), named("days", "List<LocalDate>")]);
    assert_eq!(told(MemberView::Overridable), [named("days", "java.util.List<java.time.LocalDate>")]);
}
