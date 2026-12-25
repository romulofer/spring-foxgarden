//! What a Java file alone tells of its types.

use super::{JAVA_CLASS, java, names};
use crate::code_model::*;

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
