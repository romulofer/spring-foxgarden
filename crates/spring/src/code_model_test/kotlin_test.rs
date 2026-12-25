//! What a Kotlin file alone tells of its types.

use super::{kotlin, names};
use crate::code_model::*;
use crate::told_this_test::with_this_told;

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
pub(super) fn kotlin_this_members(source: &str, needle: &str) -> Vec<String> {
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
pub(super) fn kotlin_receiver(source: &str, needle: &str, receiver: &str) -> Option<(String, MemberView, bool)> {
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
