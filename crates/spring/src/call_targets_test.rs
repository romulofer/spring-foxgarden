use super::*;
use crate::told_this_test::with_this_told;

fn parse(language_id: &str, source: &str) -> Tree {
    let language = if language_id == JAVA { tree_sitter_java::LANGUAGE.into() } else { crate::kotlin_grammar::LANGUAGE.into() };
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&language).expect("a bundled grammar must load");
    parser.parse(source, None).expect("parse")
}

/// What the call before the `|` in `marked` may be of: `Order.find`, with the
/// members to follow in between, `new Order` for what creates one.
fn told(language_id: &str, marked: &str) -> Vec<String> {
    let start = marked.find('|').expect("a caret");
    let source = marked.replacen('|', "", 1);
    let tree = parse(language_id, &source);
    let targets = call_targets(language_id, &tree, &source, start).into_iter().flat_map(|target| {
        let owners = with_this_told(language_id, &tree, &source, target.owner.clone());
        owners.into_iter().map(move |owner| CallTarget { owner, ..target.clone() })
    });
    let written = |target: CallTarget| {
        let steps: String = target.owner.steps.iter().map(|step| format!(".{}", step.name)).collect();
        match target.owner.view {
            MemberView::Constructors => format!("new {}{steps}", target.owner.type_name),
            MemberView::StaticInside if language_id == KOTLIN => format!("static {}{steps}.{}", target.owner.type_name, target.name),
            _ => format!("{}{steps}.{}", target.owner.type_name, target.name),
        }
    };
    targets.map(written).collect()
}

fn java(statement: &str) -> Vec<String> {
    told(JAVA, &format!("import shop.Order;\nclass Shop extends Base {{\n    Orders orders;\n    class Inner {{\n        void run(Order order) {{\n            {statement}\n        }}\n    }}\n}}\n"))
}

fn kotlin(statement: &str) -> Vec<String> {
    told(KOTLIN, &format!("import shop.Order\nclass Shop(val orders: Orders) : Base(1) {{\n    fun run(order: Order) {{\n        {statement}\n    }}\n}}\n"))
}

const NONE: [&str; 0] = [];

#[test]
fn a_java_call_is_of_a_method_of_what_comes_before_it() {
    assert_eq!(java("order.add(|);"), ["Order.add"]);
    assert_eq!(java("order.lines().get(0).add(1, |);"), NONE, "not where the arguments start");
    assert_eq!(java("order.lines().first().add(|1);"), ["Order.lines.first.add"]);
    assert_eq!(java("Order.of(|);"), ["Order.of"]);
    assert_eq!(java("Order.<String>of(|);"), ["Order.of"]);
    assert_eq!(java("order\n    .add (|);"), ["Order.add"]);
    assert_eq!(java("super.run(|);"), ["Object.run"]);
}

#[test]
fn a_call_on_nothing_is_of_a_type_around() {
    assert_eq!(java("add(|);"), ["Shop.Inner.add", "Shop.add"]);
    assert_eq!(kotlin("add(|)"), ["Shop.add", "static Shop.add"]);
    // Of what `this` is there first.
    assert_eq!(kotlin("order.apply { add(|) }"), ["Order.add", "Shop.add", "static Shop.add"]);
    assert_eq!(kotlin("order.edit { add(|) }"), ["Order.edit.add", "Shop.add", "static Shop.add"]);
}

#[test]
fn a_constructor_is_called_by_its_type() {
    assert_eq!(java("new Order(|);"), ["new Order"]);
    assert_eq!(java("new Inner(|);"), ["new Shop.Inner"]);
    assert_eq!(java("new java.util.ArrayList<>(|);"), ["new ArrayList"]);
    assert_eq!(kotlin("Order(|)"), ["new Order", "Shop.Order", "static Shop.Order"]);
    assert_eq!(kotlin("shop.Order(|)").first().map(String::as_str), Some("new Order"));
    assert_eq!(told(JAVA, "class A extends B { A() { this(|); } }"), ["new A"]);
    assert_eq!(told(JAVA, "class A extends B { A() { super(|); } }"), ["new B"]);
    assert_eq!(told(JAVA, "enum A { X(|1); A(int a) { } }"), ["new A"]);
    assert_eq!(told(KOTLIN, "enum class A(val a: Int) { X(|1) }"), ["new A"]);
    assert_eq!(told(KOTLIN, "class A(a: Int) : B(|a)").first().map(String::as_str), Some("new B"));
    assert_eq!(told(KOTLIN, "class A(a: Int) : B(a) {\n    constructor() : this(|1)\n}"), ["new A"]);
}

#[test]
fn an_annotation_calls_nothing() {
    assert_eq!(told(JAVA, "class A { @Column(|name = \"a\") int a; }"), NONE);
    assert_eq!(told(KOTLIN, "class A(@field:Column(|name = \"a\") val a: Int)"), NONE);
}

#[test]
fn a_parameter_reads_as_its_language_writes_it() {
    let of = |language_id, type_, name| parameter_text(language_id, type_, name).unwrap();
    assert_eq!(of(JAVA, "Long", "id"), "Long id");
    assert_eq!(of(JAVA, "Object...", ""), "Object...");
    assert_eq!(of(KOTLIN, "Long", "id"), "id: Long");
    assert_eq!(of(KOTLIN, "Long", ""), "Long");
    assert_eq!(of(KOTLIN, "Long...", "ids"), "vararg ids: Long");
    assert_eq!(parameter_text("python", "int", "a"), None);
}

/// Every keystroke leaves a file like these.
#[test]
fn unfinished_code_is_no_problem() {
    for (language_id, source) in [
        (JAVA, "class Aé extends B { Aé() { this(new Box<é(\"é\", a.<b>c(d[0](, @X("),
        (KOTLIN, "class Aé : B(1, a?.b(\"${é(\") { c<é>(this@Aé.d(é {}(, @x:Y("),
    ] {
        for end in (0..=source.len()).filter(|end| source.is_char_boundary(*end)) {
            let typed = &source[..end];
            let tree = parse(language_id, typed);
            for start in (0..=end).filter(|start| typed.is_char_boundary(*start)) {
                call_targets(language_id, &tree, typed, start);
            }
        }
    }
}

#[test]
fn an_argument_may_name_its_parameter_in_kotlin() {
    let name = |argument| argument_name(KOTLIN, argument);
    assert_eq!([name(" id = 1, a)"), name("id=x"), name("id == x"), name("id"), name("id.a = 1"), name("= 1")], [Some("id"), Some("id"), None, None, None, None]);
    assert_eq!(argument_name(JAVA, "id = 1"), None, "an assignment");
}
