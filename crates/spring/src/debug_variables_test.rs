use super::*;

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
    debug_variable_path(crate::JAVA, &tree, &source, byte, paused).map(|path| path.join("."))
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
    assert_eq!(in_method("print(Shop.|this); // paused"), None);
    assert_eq!(in_method("|Order other = order; // paused"), None);
    assert_eq!(in_method("run(order::|save); // paused"), None);
    assert_eq!(in_method("run(|order::save); // paused").as_deref(), Some("order"));
    assert_eq!(in_method("print(\"the |order\"); // paused"), None);
    assert_eq!(in_method("print(1); // paused\n// the |order"), None);
}

#[test]
fn a_static_field_is_not_in_the_object() {
    assert_eq!(in_method("print(|count); // paused"), None);
    assert_eq!(path_at("enum E { |A; void m() {\nprint(1); // paused\n} }"), None);
    assert_eq!(path_at("enum E { A; void m() {\nprint(|A); // paused\n} }"), None);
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
    assert_eq!(path_in(crate::KOTLIN), Some(vec!["order".to_string()]));
    assert_eq!(path_in("python"), None);
}
