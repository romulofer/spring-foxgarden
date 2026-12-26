use super::*;
use crate::debug_variables::debug_variables_test::shown_start;

/// The path to the name right after `|` for a program paused on the line that
/// ends in `// paused`.
fn path_at(marked: &str) -> Option<String> {
    let byte = marked.find('|').expect("a |");
    let source = marked.replacen('|', "", 1);
    let line = source.lines().find(|line| line.ends_with("// paused")).expect("a paused line");
    let indent = line.len() - line.trim_start().len();
    let paused = line.as_ptr() as usize - source.as_ptr() as usize + indent;
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&crate::kotlin_grammar::LANGUAGE.into()).unwrap();
    let tree = parser.parse(&source, None).unwrap();
    assert!(!tree.root_node().has_error(), "{source}");
    variable_path(&tree, &source, byte, paused).map(|path| {
        let names: Vec<String> = path.steps.iter().map(|step| step.names.join("/")).collect();
        let unless = path.steps[0].unless_beside.iter();
        let unless: String = unless.map(|name| format!(" unless {name}")).collect();
        format!("{}{}{unless}", shown_start(path.start), names.join("."))
    })
}

/// `body` in a method of a class with the properties `last` and `items`, of
/// which `limit` is a parameter.
fn in_method(body: &str) -> Option<String> {
    path_at(&format!("class Shop(val last: Order, seed: Int) : Base() {{\n  val items = seed\n  fun total(limit: Int) {{\n    {body}\n  }}\n}}\n"))
}

#[test]
fn a_parameter_and_a_local_are_the_frames_own() {
    assert_eq!(in_method("print(|limit) // paused").as_deref(), Some("limit"));
    assert_eq!(in_method("var |sum = 1\nprint(sum) // paused").as_deref(), Some("sum"));
    assert_eq!(in_method("val (a, b) = limit to 1\nprint(|b) // paused").as_deref(), Some("b"));
    assert_eq!(in_method("for (order in items) {\nprint(|order) // paused\n}").as_deref(), Some("order"));
    assert_eq!(in_method("try { run() } catch (e: Exception) {\nprint(|e) // paused\n}").as_deref(), Some("e"));
    assert_eq!(in_method("when (val x = limit) {\n1 -> print(|x) // paused\n}").as_deref(), Some("x"));
    assert_eq!(in_method("print(\"${|limit}\") // paused").as_deref(), Some("limit"));
    assert_eq!(in_method("return |limit // paused").as_deref(), Some("limit"));
}

#[test]
fn a_property_is_reached_through_this_whether_declared_or_inherited() {
    for (body, expected) in [
        ("print(|last) // paused", "this.last"),
        ("print(|items) // paused", "this.items"),
        ("print(this.|items) // paused", "this.items"),
        ("print(|inherited) // paused", "this.inherited"),
        ("print(|this) // paused", "this"),
        ("print(\"$|this\") // paused", "this"),
        ("print(\"$|items\") // paused", "this.items"),
        ("print(|this@Shop) // paused", "this"),
        ("print(this@|Shop) // paused", "this"),
        ("print(this@Shop.|items) // paused", "this.items"),
        ("print(last.|id) // paused", "this.last.id"),
        ("print(limit?.customer.|name) // paused", "limit.customer.name"),
        ("print(|last.save()) // paused", "this.last"),
    ] {
        assert_eq!(in_method(body).as_deref(), Some(expected), "{body}");
    }
}

#[test]
fn what_needs_a_call_or_is_no_variable_has_no_path() {
    for body in [
        "last.|save() // paused",
        "|save() // paused",
        "print(find().|id) // paused",
        "print(|Status.ACTIVE) // paused",
        "print(super.|last) // paused",
        "print(|this@Mall) // paused",
        "save(|limit = 1) // paused",
        "print(1 |shl 2) // paused",
        "items.forEach { return@|forEach } // paused",
        "val a: |Order = last // paused",
    ] {
        assert_eq!(in_method(body), None, "{body}");
    }
    assert_eq!(path_at("class Shop {\n  fun |total() {\n    print() // paused\n  }\n}\n"), None);
}

#[test]
fn a_lambdas_own_variables_count_in_it_and_the_frame_tells_its_this() {
    assert_eq!(in_method("items.filter { |it > 1 } // paused").as_deref(), Some("it"));
    assert_eq!(in_method("items.map { order -> |order } // paused").as_deref(), Some("order"));
    assert_eq!(in_method("items.map {\n|it\n}\nprint(1) // paused"), None, "it is over");
    assert_eq!(in_method("items.map { a ->\nprint(|it) // paused\n}"), None);
    for (body, expected) in [
        ("last.apply {\nprint(|items) // paused\n}", "this/this$0.items unless this@lambda unless this@apply"),
        ("last.apply {\nprint(|inherited) // paused\n}", "this/this$0.inherited unless this@lambda unless this@apply"),
        ("last.apply {\nprint(|this) // paused\n}", "this@lambda/this@apply/this/this$0"),
        ("fold(0, {\nprint(|this) // paused\n})", "this@lambda/this@fold/this/this$0"),
        ("items.fold(0) {\nprint(|this) // paused\n}", "this@lambda/this@fold/this/this$0"),
        ("last.apply {\nprint(|this@Shop) // paused\n}", "this/this$0"),
        ("last.apply { items.map {\nprint(|this) // paused\n} }", "this/this$0 unless this@lambda unless this@map unless this@apply"),
        // The function's own, for a program paused in the lambda.
        ("print(|items)\nlast.apply {\nprint(1) // paused\n}", "this/this$0.items"),
    ] {
        assert_eq!(in_method(body).as_deref(), Some(expected), "{body}");
    }
    assert_eq!(in_method("val task: Order.() -> Unit = {\nprint(|items) // paused\n}"), None, "what it is given to is not known");
    assert_eq!(in_method("last.apply { print(|items) }\nprint(1) // paused"), None, "not in it");
    assert_eq!(in_method("last.apply {\nprint(|limit) // paused\n}").as_deref(), Some("limit"));
}

#[test]
fn an_extension_functions_this_is_what_it_extends() {
    let in_extension = |body: &str| path_at(&format!("fun Order.toDto(limit: Int) {{\n  {body}\n}}\n"));
    assert_eq!(in_extension("print(|this) // paused").as_deref(), Some("this@toDto"));
    assert_eq!(in_extension("print(|id) // paused").as_deref(), Some("this@toDto.id"));
    assert_eq!(in_extension("print(this@toDto.|id) // paused").as_deref(), Some("this@toDto.id"));
    assert_eq!(in_extension("print(|limit) // paused").as_deref(), Some("limit"));
    // In a class the name may be of either `this`.
    let in_class = |name: &str| path_at(&format!("class A {{\n  val id = 1\n  fun Order.toDto() {{\n    print({name}) // paused\n  }}\n}}\n"));
    assert_eq!(in_class("|id"), None);
    assert_eq!(in_class("|name"), None);
    assert_eq!(path_at("fun main() {\n  print(|id) // paused\n}\n"), None, "there is no this");
}

#[test]
fn another_functions_variable_of_the_same_name_is_not_this_frames() {
    let source = |there: &str| format!("class A(val size: Int) {{\n  fun a(size: Int) {{\n    print(size) // paused\n  }}\n  {there}\n}}\n");
    assert_eq!(path_at(&source("fun b(size: Int) { print(|size) }")), None);
    assert_eq!(path_at(&source("fun b() { print(|size) }")), None, "the frame's `size` is its parameter");
    let nested = "class A {\n  val task = object : Task {\n    val left = 1\n    fun go() { print(|left) }\n  }\n  fun a() {\n    print(1) // paused\n  }\n}\n";
    assert_eq!(path_at(nested), None, "another object's");
}

#[test]
fn an_inner_object_leads_to_the_one_around_it() {
    let inner = |modifiers: &str, name: &str| {
        path_at(&format!("class A(val size: Int) {{\n  {modifiers} class B {{\n    val left = 1\n    fun go() {{\n      print({name}) // paused\n    }}\n  }}\n}}\n"))
    };
    assert_eq!(inner("inner", "|left").as_deref(), Some("this.left"));
    assert_eq!(inner("inner", "|size").as_deref(), Some("this.this$0.size"));
    assert_eq!(inner("inner", "this@A.|size").as_deref(), Some("this.this$0.size"));
    assert_eq!(inner("inner", "|this@A").as_deref(), Some("this.this$0"));
    assert_eq!(inner("private inner", "|this@B").as_deref(), Some("this"));
    assert_eq!(inner("private", "|this@A"), None, "it has no object around it");

    let object = |function: &str, name: &str| {
        path_at(&format!("class A(val size: Int) {{\n  {function} {{\n    run(object : Task {{\n      override fun go(at: Int) {{\n        print({name}) // paused\n      }}\n    }})\n  }}\n}}\n"))
    };
    assert_eq!(object("fun a(limit: Int)", "|size").as_deref(), Some("this.this$0.size"));
    assert_eq!(object("fun a(limit: Int)", "|limit").as_deref(), Some("this.$limit"));
    assert_eq!(object("fun a(limit: Int)", "\"$|limit ${size}\"").as_deref(), Some("this.$limit"));
    assert_eq!(object("fun a(limit: Int)", "|at").as_deref(), Some("at"));
    assert_eq!(object("fun Order.a(limit: Int)", "|size"), None, "the order may have one too");
    assert_eq!(object("fun Order.a(limit: Int)", "|limit").as_deref(), Some("this.$limit"));
}

#[test]
fn what_a_file_an_object_or_a_companion_declares_is_a_static_field_of_a_class() {
    let source = |name: &str, code: &str| format!("var total = 3\nfun other(total: Int) = total\nfun main() {{\n  {code}print({name}) // paused\n}}\n");
    assert_eq!(path_at(&source("|total", "")).as_deref(), Some("static total"));
    assert_eq!(path_at(&source("|total.length", "")).as_deref(), Some("static total"));
    assert_eq!(path_at(&source("|total", "val total = 1\n")).as_deref(), Some("total"));
    let in_lambda = path_at(&source("|total", "items.map { \n"). replace("// paused\n", "// paused\n}\n"));
    assert_eq!(in_lambda.as_deref(), Some("static total unless this@lambda unless this@map"));
    assert_eq!(path_at("val total = 3\nfun Order.show() {\n  print(|total) // paused\n}\n"), None, "the order may have one");

    let class = |header: &str, name: &str| {
        path_at(&format!("val total = 1\n{header} {{\n  val port = 80\n  companion object {{ var count = 5\n const val MAX = 9 }}\n  fun show() {{\n    print({name}) // paused\n  }}\n}}\n"))
    };
    assert_eq!(class("class Shop", "|count").as_deref(), Some("static count"));
    assert_eq!(class("class Shop", "|MAX").as_deref(), Some("static MAX"));
    assert_eq!(class("class Shop", "Shop.|MAX").as_deref(), Some("static MAX"));
    assert_eq!(class("class Shop", "|port").as_deref(), Some("this.port"));
    assert_eq!(class("class Shop", "Shop.|port"), None);
    assert_eq!(class("class Shop", "|total"), None, "a field of another class, which may not be initialized");
    assert_eq!(path_at("class Shop {\n  companion object { val |count = 5 }\n  fun b() {\n print() // paused\n }\n}\n").as_deref(), Some("static count"));
    assert_eq!(path_at("class Shop {\n  companion object {\n    val |count = 5\n    fun a() {\n print() // paused\n }\n  }\n}\n"), None, "the companion's class has no such field");
    assert_eq!(class("object Shop", "|port").as_deref(), Some("static port"));
    assert_eq!(class("object Shop", "Shop.port.|size").as_deref(), Some("static port.size"));
    assert_eq!(class("object Shop", "Mall.|port"), None);
}

#[test]
fn a_variable_an_object_can_change_is_shared_with_it() {
    let source = |keyword: &str| format!("fun a() {{\n  {keyword} sum = 0\n  run(object : Task {{\n    override fun go() {{\n      print(|sum) // paused\n    }}\n  }})\n}}\n");
    assert_eq!(path_at(&source("val")).as_deref(), Some("this.$sum"));
    // What that is, `Ref$IntRef`, its type tells (`held_field`).
    assert_eq!(path_at(&source("var")).as_deref(), Some("this.$sum"));
}
