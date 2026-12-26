use super::*;

/// The names on the way to a variable, those the debugger may use for the same
/// step with a `/` between, after a `=` when the first is an expression.
fn shown(path: DebugVariablePath) -> String {
    let names: Vec<String> = path.steps.iter().map(|step| step.names.join("/")).collect();
    format!("{}{}", shown_start(path.start), names.join("."))
}

/// The path of the variable at `|` in `source`, with the program paused on the
/// line that ends in `// paused`.
fn path_at(source: &str) -> Option<String> {
    let byte = source.find('|').expect("a | marks the pointer");
    let source = source.replacen('|', "", 1);
    let line_start = source[..source.find("// paused").expect("a paused line")].rfind('\n').map_or(0, |at| at + 1);
    let paused = line_start + source[line_start..].find(|c: char| !c.is_whitespace()).unwrap();
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&tree_sitter_java::LANGUAGE.into()).expect("a bundled grammar must load");
    let tree = parser.parse(&source, None).expect("parse");
    assert!(!tree.root_node().has_error(), "{source}");
    debug_variable_path(crate::JAVA, &tree, &source, byte, paused).map(shown)
}

fn in_method(body: &str) -> Option<String> {
    path_at(&format!("class Shop extends Base {{\n  Order last;\n  static int count;\n  void sell(Order order) {{\n{body}\n  }}\n}}\n"))
}

#[test]
fn a_parameter_and_a_local_are_the_frames_own() {
    assert_eq!(in_method("print(|order); // paused").as_deref(), Some("order"));
    assert_eq!(in_method("int |sum = 1;\nprint(sum); // paused").as_deref(), Some("sum"));
    assert_eq!(in_method("int sum = 1;\nprint(items[|sum]); // paused").as_deref(), Some("sum"));
}

#[test]
fn a_field_is_reached_through_this_whether_declared_or_inherited() {
    assert_eq!(in_method("print(|last); // paused").as_deref(), Some("this.last"));
    assert_eq!(in_method("print(this.|last); // paused").as_deref(), Some("this.last"));
    assert_eq!(in_method("print(|inherited); // paused").as_deref(), Some("this.inherited"));
    assert_eq!(in_method("print(|this); // paused").as_deref(), Some("this"));
}

#[test]
fn a_field_of_an_object_goes_through_the_names_before_it() {
    assert_eq!(in_method("print(order.customer.|name); // paused").as_deref(), Some("order.customer.name"));
    assert_eq!(in_method("print(order.|customer.name); // paused").as_deref(), Some("order.customer"));
    assert_eq!(in_method("print(last.|id); // paused").as_deref(), Some("this.last.id"));
}

#[test]
fn what_needs_a_call_or_is_no_variable_has_no_path() {
    assert_eq!(in_method("order.|save(); // paused"), None);
    assert_eq!(in_method("|order.save(); // paused").as_deref(), Some("order"));
    assert_eq!(in_method("print(find().|id); // paused"), None);
    assert_eq!(in_method("print(|Status.ACTIVE); // paused"), None);
    assert_eq!(in_method("print(Status.|ACTIVE); // paused"), None);
    assert_eq!(in_method("print(super.|last); // paused"), None);
    assert_eq!(in_method("print(Shop.|this); // paused").as_deref(), Some("this"));
    assert_eq!(in_method("print(Mall.|this); // paused"), None);
    assert_eq!(in_method("|Order other = order; // paused"), None);
    assert_eq!(in_method("run(order::|save); // paused"), None);
    assert_eq!(in_method("run(|order::save); // paused").as_deref(), Some("order"));
    assert_eq!(in_method("print(\"the |order\"); // paused"), None);
    assert_eq!(in_method("print(1); // paused\n// the |order"), None);
}

/// A class with `static` fields around `members`.
fn with_statics(members: &str) -> Option<String> {
    path_at(&format!("class Shop {{\n  static int count;\n  static Order first;\n  static String title;\n  static int[] sizes;\n  static final int LIMIT = -5;\n  static final Integer BOXED = 5;\n  static final int LATE = find();\n{members}\n}}\n"))
}

#[test]
fn a_static_field_is_evaluated_without_running_a_to_string() {
    let in_method = |code: &str| with_statics(&format!("static void sell(int size) {{\n{code}\n}}"));
    let held = |field: &str| Some(format!("= java.util.stream.Stream.of((Object) {field}).toArray().0"));
    assert_eq!(in_method("print(|count); // paused").as_deref(), Some("= count"));
    assert_eq!(in_method("print(Shop.|count); // paused").as_deref(), Some("= Shop.count"));
    assert_eq!(in_method("print(|title); // paused").as_deref(), Some("= title"));
    assert_eq!(in_method("print(|first); // paused"), held("first"));
    assert_eq!(in_method("print(|sizes); // paused"), held("sizes"));
    assert_eq!(in_method("print(|BOXED); // paused"), held("BOXED"));
    assert_eq!(in_method("print(first.|id); // paused"), held("first").map(|path| path + ".id"));
    assert_eq!(in_method("print(Shop.first.|id); // paused"), held("Shop.first").map(|path| path + ".id"));
    assert_eq!(in_method("print(Shop.|size); // paused"), None, "a parameter's name");
    assert_eq!(in_method("int count = 1;\nprint(|count); // paused").as_deref(), Some("count"));
}

/// Naming a field of a class that no code has used yet runs its initializers.
#[test]
fn a_static_field_is_evaluated_only_where_its_class_is_initialized() {
    let nested = |modifiers: &str, name: &str| with_statics(&format!("{modifiers} class Desk {{ void go() {{\nprint({name}); // paused\n}} }}"));
    assert_eq!(nested("", "|count").as_deref(), Some("= count"), "its object is held by one of the outer class");
    assert_eq!(nested("static", "|count"), None);
    assert_eq!(nested("static", "Shop.|count"), None);
    assert_eq!(nested("static", "|LIMIT").as_deref(), Some("= (int) -5"));
    assert_eq!(nested("static", "|LATE"), None);
    assert_eq!(nested("static", "|BOXED"), None);
    let anonymous = "static Task task() { return new Task() { public void go() {\nprint(|count); // paused\n} }; }";
    assert_eq!(with_statics(anonymous).as_deref(), Some("= count"));
    let beside = |field: &str| with_statics(&format!("static class Desk {{ static int open; static final String NAME = \"d\"; }}\nvoid go() {{\nprint(Desk.|{field}); // paused\n}}"));
    assert_eq!(beside("open"), None);
    assert_eq!(beside("NAME").as_deref(), Some("= (String) \"d\""));
    let in_enum = "enum E { A; static class Desk { void go() {\nprint(|A); // paused\n} } }";
    assert_eq!(path_at(in_enum), None);
}

#[test]
fn an_enums_constants_are_static_fields_of_it() {
    let held = Some("= java.util.stream.Stream.of((Object) A).toArray().0");
    assert_eq!(path_at("enum E { A; void m() {\nprint(|A); // paused\n} }").as_deref(), held);
    assert_eq!(path_at("enum E { |A; void m() {\nprint(1); // paused\n} }"), None, "its declaration");
    let body = "enum E { A { void m() {\nprint(|size); // paused\n} }; int size; }";
    assert_eq!(path_at(body).as_deref(), Some("this.size"), "the constant is an object of the enum");
}

#[test]
fn an_arrays_length_is_how_many_elements_it_has() {
    assert_eq!(element_count(crate::JAVA, "int[]", 0, "length").as_deref(), Some("int"));
    assert_eq!(element_count(crate::JAVA, "Rope", 0, "length"), None, "a field of its own");
    assert_eq!(element_count(crate::JAVA, "ArrayList", 3, "size"), None, "Java calls that one");
    assert_eq!(element_count(crate::KOTLIN, "Order[]", 0, "size").as_deref(), Some("int"));
    assert_eq!(element_count(crate::KOTLIN, "ArrayList", 3, "size").as_deref(), Some("int"));
    assert_eq!(element_count(crate::KOTLIN, "Shop", 0, "size"), None);
}

#[test]
fn another_methods_variable_of_the_same_name_is_not_this_frames() {
    let source = "class A {\n  int size;\n  void a(int size) {\n    print(size); // paused\n  }\n  void b(int |size) {}\n}";
    assert_eq!(path_at(source), None);
    let field = "class A {\n  int size;\n  void a(int size) {\n    print(size); // paused\n  }\n  void b() { print(|size); }\n}";
    assert_eq!(path_at(field), None, "the frame's `size` is its parameter");
    let seen = "class A {\n  int size;\n  void a() {\n    print(size); // paused\n  }\n  void b() { print(|size); }\n}";
    assert_eq!(path_at(seen).as_deref(), Some("this.size"));
}

#[test]
fn another_loops_variable_of_the_same_name_is_not_this_ones() {
    let loops = |first: &str, second: &str| {
        in_method(&format!("for (int i = 0; i < 3; i++) {{\nprint({first}); // paused\n}}\nfor (int i = 0; i < 3; i++) {{\nprint({second});\n}}"))
    };
    assert_eq!(loops("|i", "i").as_deref(), Some("i"));
    assert_eq!(loops("i", "|i"), None);
    assert_eq!(in_method("for (Order each : all) {\nprint(|each); // paused\n}").as_deref(), Some("each"));
}

#[test]
fn a_variable_declared_further_along_the_paused_line_counts() {
    assert_eq!(in_method("all.forEach(each -> print(|each)); // paused").as_deref(), Some("each"));
    assert_eq!(in_method("all.forEach((each, at) -> print(|at)); // paused").as_deref(), Some("at"));
    assert_eq!(in_method("try { run();\n} catch (Exception e) { print(|e); // paused\n}").as_deref(), Some("e"));
    assert_eq!(in_method("try (Reader in = open()) {\nprint(|in); // paused\n}").as_deref(), Some("in"));
    assert_eq!(in_method("if (last instanceof Gift gift) {\nprint(|gift); // paused\n}").as_deref(), Some("gift"));
}

#[test]
fn an_anonymous_class_has_its_own_this() {
    let source = |inner: &str, outer: &str| {
        format!("class A {{\n  int size;\n  void a() {{\n    run(new Task() {{\n      int left;\n      void go() {{ print({inner}); }}\n    }});\n    print({outer}); // paused\n  }}\n}}")
    };
    assert_eq!(path_at(&source("|left", "size")), None);
    assert_eq!(path_at(&source("|this", "size")), None);
    assert_eq!(path_at(&source("|size", "size")), None, "the inner object is not the frame's");
    assert_eq!(path_at(&source("left", "|size")).as_deref(), Some("this.size"));
}

#[test]
fn an_inner_object_leads_to_the_one_around_it() {
    let inner = |name: &str| path_at(&format!("class A {{\n  int size;\n  class B {{\n    int left;\n    class C {{ void go() {{\n      print({name}); // paused\n    }} }}\n  }}\n}}"));
    assert_eq!(inner("|left").as_deref(), Some("this.this$1.left"));
    assert_eq!(inner("|size").as_deref(), Some("this.this$1.this$0.size"));
    assert_eq!(inner("A.this.|size").as_deref(), Some("this.this$1.this$0.size"));
    assert_eq!(inner("B.|this").as_deref(), Some("this.this$1"));
    assert_eq!(inner("C.|this").as_deref(), Some("this"));

    let anonymous = |modifiers: &str| path_at(&format!("class A {{\n  int size;\n  {modifiers} void a() {{\n    run(new Task() {{ public void go() {{\n      print(|size); // paused\n    }} }});\n  }}\n}}"));
    assert_eq!(anonymous("").as_deref(), Some("this.this$0.size"));
    assert_eq!(anonymous("static"), None, "there is no object around it");
    let nested = "class A {\n  static class B {\n    int size;\n    class C { void go() {\n      print(|size); // paused\n    } }\n  }\n}";
    assert_eq!(path_at(nested).as_deref(), Some("this.this$0/this$1.size"), "javac's name and Eclipse's");
    let of_static = "class A {\n  int size;\n  static class B { void go() {\n    print(|size); // paused\n  } }\n}";
    assert_eq!(path_at(of_static), None);
}

#[test]
fn an_object_made_in_a_method_has_copies_of_its_variables() {
    let source = |code: &str| format!("class A {{\n  void a(Order order) {{\n    run(new Task() {{ public void go(int at) {{\n      {code} // paused\n    }} }});\n  }}\n}}");
    assert_eq!(path_at(&source("print(order.|id);")).as_deref(), Some("this.val$order.id"));
    assert_eq!(path_at(&source("print(|at);")).as_deref(), Some("at"));
    assert_eq!(path_at(&source("each(it -> print(|order));")).as_deref(), Some("this.val$order"));
    let lambda = "class A {\n  void a(Order order) {\n    run(() -> {\n      print(|order); // paused\n    });\n  }\n}";
    assert_eq!(path_at(lambda).as_deref(), Some("order"), "a lambda's frame lists it");
}

/// Only the running program tells what a superclass from a library declares.
#[test]
fn what_an_inner_object_may_have_inherited_is_told_from_what_is_around_it() {
    let source = "class A {\n  int size;\n  void a(Order order) {\n    run(new Task() { public void go() {\n      print(size + order); // paused\n    } });\n  }\n}";
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&tree_sitter_java::LANGUAGE.into()).expect("a bundled grammar must load");
    let tree = parser.parse(source, None).expect("parse");
    let paused = source.find("print").unwrap();
    for (name, written) in [("size +", "size"), ("order);", "order")] {
        let path = debug_variable_path(crate::JAVA, &tree, source, source.find(name).unwrap(), paused).unwrap();
        assert_eq!((path.steps[1].written.as_str(), path.steps[1].unless_beside.as_slice()), (written, [written.to_string()].as_slice()));
    }
}

#[test]
fn a_records_component_is_its_field() {
    let source = "record Point(int x, int y) {\n  int sum() {\n    return |x + y; // paused\n  }\n}";
    assert_eq!(path_at(source).as_deref(), Some("this.x"));
    let compact = "record Point(int x, int y) {\n  Point {\n    check(|x); // paused\n  }\n}";
    assert_eq!(path_at(compact).as_deref(), Some("x"), "the field is not set yet");
}

#[test]
fn each_language_is_read_by_its_own_grammar() {
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&crate::kotlin_grammar::LANGUAGE.into()).expect("a bundled grammar must load");
    let source = "fun main() {\n  val order = 1\n  println(order)\n}\n";
    let tree = parser.parse(source, None).expect("parse");
    let byte = source.rfind("order").unwrap();
    let path_in = |language: &str| debug_variable_path(language, &tree, source, byte, byte);
    assert_eq!(path_in(crate::KOTLIN), Some(DebugVariablePath::listed(["order"])));
    assert_eq!(path_in("python"), None);
}

/// How a test writes where a path starts.
pub(crate) fn shown_start(start: DebugVariableStart) -> &'static str {
    match start {
        DebugVariableStart::Listed => "",
        DebugVariableStart::Evaluated => "= ",
        DebugVariableStart::Static => "static ",
    }
}

#[test]
fn a_static_field_from_another_file_is_looked_for_in_the_paused_class() {
    let in_shop = |modifier: &str, name: &str| {
        path_at(&format!("class Shop extends Base {{\n  {modifier} void sell() {{\n    print({name}); // paused\n  }}\n}}\n"))
    };
    assert_eq!(in_shop("", "|LIMIT").as_deref(), Some("static LIMIT"));
    assert_eq!(in_shop("", "|count").as_deref(), Some("this.count"));
    assert_eq!(in_shop("static", "|count").as_deref(), Some("static count"));
    assert_eq!(in_shop("static", "|count.size").as_deref(), Some("static count"));
    assert_eq!(in_shop("static", "|Status.ACTIVE"), None);
}

#[test]
fn a_changing_variable_shared_with_a_lambda_is_in_a_field() {
    let held = |is_plain| Some(DebugHeldField { name: "element".to_string(), is_plain });
    assert_eq!(held_field(crate::KOTLIN, "Ref$IntRef"), held(true));
    assert_eq!(held_field(crate::KOTLIN, "kotlin.jvm.internal.Ref$ObjectRef"), held(false), "whose toString() is the program's");
    assert_eq!(held_field(crate::KOTLIN, "int"), None);
    assert_eq!(held_field(crate::JAVA, "Ref$IntRef"), None);
}
