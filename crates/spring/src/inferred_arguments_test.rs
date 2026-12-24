use fg_extension::{GivenValue, MemberStep, MemberView, ReceiverType, StepKind};
use tree_sitter::Tree;

use crate::across_languages::member_type;
use crate::code_model::{argument_type, member_depends_on_arguments, receiver_type};
use crate::library_types::call;
use crate::told_this_test::with_this_told;
use crate::{JAVA, KOTLIN};

fn parse(language_id: &str, source: &str) -> Tree {
    let mut parser = tree_sitter::Parser::new();
    let language = if language_id == JAVA { tree_sitter_java::LANGUAGE } else { crate::kotlin_grammar::LANGUAGE };
    parser.set_language(&language.into()).unwrap();
    parser.parse(source, None).unwrap()
}

/// A value of the type `written`: `->Order` for a function that returns one,
/// `data=Order` for one given by its parameter's name, `_` for one whose type is
/// not known.
fn value(written: &str) -> GivenValue {
    let (name, written) = written.split_once('=').map_or((None, written), |(name, written)| (Some(name.to_string()), written));
    let (is_function, type_name) = written.strip_prefix("->").map_or((false, written), |returned| (true, returned));
    let type_ = ReceiverType {
        type_name: type_name.to_string(),
        source_name: String::new(),
        view: MemberView::Outside,
        in_this_file: false,
        library_names: Vec::new(),
        steps: Vec::new(),
        is_the_receivers: false, otherwise: None, excluded: Vec::new(),
    };
    GivenValue { supertypes: Vec::new(), range: 0..0, is_function, name, type_: (type_name != "_").then_some(type_) }
}

fn called(name: &str, given: &[&str]) -> MemberStep {
    MemberStep { arguments: Some(given.len()), given: given.iter().map(|written| value(written)).collect(), ..call(name) }
}

fn told(reader: &str, language_id: &str, source: &str, type_name: &str, step: &MemberStep) -> Option<String> {
    member_type(reader, language_id, &parse(language_id, source), source, type_name, step).map(|found| found.type_name)
}

const JAVA_REPLY: &str = "package api;
import java.util.*;
import java.util.function.*;
class Reply<T> {
    T data;
    Reply(T data) { }
    Reply(T data, String message) { }
    static <T> Reply<T> ok(T data) { return null; }
    static Reply<Void> ok(String message) { return null; }
    static <E> Reply<List<E>> all(Collection<? extends E> items) { return null; }
    static <E> Reply<E> any(E... items) { return null; }
    static <E> Reply<E> made(Supplier<E> maker) { return null; }
    static <E> E first(Class<E> type, List<E> items) { return null; }
    static <E extends Entity> E bound(Object any) { return null; }
    static <E> Reply<E> empty() { return null; }
    static <A, B> Reply<Map<A, B>> both(A a, B b) { return null; }
    static <E> Reply<E> same(E a, E b) { return null; }
    <R> Reply<R> with(R other) { return null; }
    <R> Reply<R> turned(Function<? super T, ? extends R> by) { return null; }
    <R> Reply<Map<T, R>> joined(Reply<R> other) { return null; }
    <T> Reply<T> hidden(T other) { return null; }
    Reply<T> orElse(T other) { return null; }
    Reply<Order> pick(Order one) { return null; }
    Reply<Line> pick(Line one) { return null; }
    Reply<Order> guess(Base one) { return null; }
    Reply<Line> guess(Other one) { return null; }
}
";

#[test]
fn a_java_methods_type_arguments_are_told_by_the_values_it_is_given() {
    for (name, given, expected) in [
        ("ok", &["shop.Order"][..], Some("Reply<shop.Order>")),
        ("ok", &["java.lang.String"], Some("Reply<java.lang.Void>")),
        ("ok", &["int"], Some("Reply<java.lang.Integer>")),
        ("ok", &["List<shop.Order>"], Some("Reply<java.util.List<shop.Order>>")),
        // Either may be meant.
        ("ok", &["_"], None),
        ("all", &["java.util.List<shop.Order>"], Some("Reply<java.util.List<shop.Order>>")),
        ("all", &["_"], Some("Reply<java.util.List>")),
        ("any", &["shop.Order"], Some("Reply<shop.Order>")),
        ("any", &["shop.Order", "shop.Order", "shop.Order"], Some("Reply<shop.Order>")),
        ("any", &[], Some("Reply")),
        ("made", &["->shop.Order"], Some("Reply<shop.Order>")),
        ("first", &["java.lang.Class<Order>", "_"], Some("Order")),
        ("bound", &["shop.Order"], Some("Entity")),
        ("empty", &[], Some("Reply")),
        ("both", &["shop.Order", "long"], Some("Reply<java.util.Map<shop.Order, java.lang.Long>>")),
        ("same", &["shop.Order", "shop.Line"], Some("Reply")),
        ("with", &["shop.Line"], Some("Reply<shop.Line>")),
        ("turned", &["->shop.Line"], Some("Reply<shop.Line>")),
        ("joined", &["Reply<shop.Line>"], Some("Reply<java.util.Map<shop.Order, shop.Line>>")),
        ("hidden", &["shop.Line"], Some("Reply<shop.Line>")),
        ("orElse", &["shop.Special"], Some("Reply<shop.Order>")),
        ("pick", &["shop.Line"], Some("Reply<Line>")),
        ("guess", &["shop.Special"], None),
    ] {
        assert_eq!(told(JAVA, JAVA, JAVA_REPLY, "Reply<shop.Order>", &called(name, given)).as_deref(), expected, "{name} {given:?}");
    }
    // A Kotlin file has other names for the JDK's types.
    let of_kotlin = |name: &str, given: &[&str]| told(KOTLIN, JAVA, JAVA_REPLY, "Reply", &called(name, given));
    assert_eq!(of_kotlin("ok", &["Int"]).as_deref(), Some("Reply<java.lang.Integer>"));
    assert_eq!(of_kotlin("ok", &["kotlin.String"]).as_deref(), Some("Reply<java.lang.Void>"));
}

#[test]
fn a_value_counts_as_each_type_it_extends() {
    let source = "package api;
class Reply<T> {
    static <T> Reply<T> of(Named<T> named) { return null; }
    static Reply<Order> pick(Base one) { return null; }
    static Reply<Line> pick(Other one) { return null; }
}
";
    let given = |name: &str, supertypes: &[&str]| {
        let supertypes = supertypes.iter().map(|supertype| supertype.to_string()).collect();
        let step = MemberStep { arguments: Some(1), given: vec![GivenValue { supertypes, ..value("shop.Box<shop.Order>") }], ..call(name) };
        told(JAVA, JAVA, source, "Reply", &step)
    };
    assert_eq!(given("of", &[]).as_deref(), Some("Reply"));
    assert_eq!(given("of", &["shop.Base", "api.Named<shop.Order>"]).as_deref(), Some("Reply<shop.Order>"));
    assert_eq!(given("pick", &[]), None);
    assert_eq!(given("pick", &["shop.Other"]).as_deref(), Some("Reply<Line>"));
}

#[test]
fn written_type_arguments_come_before_any_other() {
    let written = |name: &str, given: &[&str], arguments: &[&str]| {
        let type_arguments = arguments.iter().map(|argument| argument.to_string()).collect();
        told(JAVA, JAVA, JAVA_REPLY, "Reply", &MemberStep { type_arguments, ..called(name, given) })
    };
    assert_eq!(written("empty", &[], &["shop.Order"]).as_deref(), Some("Reply<shop.Order>"));
    assert_eq!(written("any", &["shop.Special"], &["shop.Order"]).as_deref(), Some("Reply<shop.Order>"));
    assert_eq!(written("bound", &["shop.Special"], &["shop.Order"]).as_deref(), Some("Order"));
}

const KOTLIN_CELL: &str = "package api
class Cell<T, K : Key>(val value: T, val key: K, val note: String = \"\") {
    fun <R> with(other: R, vararg more: K): Cell<R, K> = TODO()
    fun <R> map(times: Int = 1, by: (T) -> R): Cell<R, K>? = null
    fun plain(other: T): Cell<T, K> = this
    companion object {
        fun <V> of(value: V, key: Key): Cell<V, Key> = TODO()
    }
}
class Plain(val value: Int)
";

#[test]
fn a_kotlin_functions_type_arguments_are_told_by_the_values_it_is_given() {
    for (name, given, expected) in [
        ("with", &["shop.Line"][..], "Cell<shop.Line, shop.Id>"),
        ("with", &["shop.Line", "shop.Id", "shop.Id"], "Cell<shop.Line, shop.Id>"),
        ("map", &["->shop.Line"], "Cell<shop.Line, shop.Id>"),
        ("map", &["Int", "->shop.Line"], "Cell<shop.Line, shop.Id>"),
        ("map", &["by=->shop.Line", "times=Int"], "Cell<shop.Line, shop.Id>"),
        ("plain", &["shop.Special"], "Cell<shop.Order, shop.Id>"),
        ("of", &["Int", "shop.Id"], "Cell<kotlin.Int, api.Key>"),
    ] {
        let source = KOTLIN_CELL.to_string() + "class Key\n";
        let found = told(KOTLIN, KOTLIN, &source, "Cell<shop.Order, shop.Id>", &called(name, given));
        assert_eq!(found.as_deref(), Some(expected), "{name} {given:?}");
    }
}

#[test]
fn what_is_created_has_the_type_arguments_of_what_it_is_given() {
    let created = |reader: &str, language_id: &str, source: &str, type_name: &str, given: &[&str]| {
        told(reader, language_id, source, type_name, &MemberStep { kind: StepKind::Creation, ..called(type_name, given) })
    };
    let reply = |given: &[&str]| created(JAVA, JAVA, JAVA_REPLY, "Reply", given);
    assert_eq!(reply(&["shop.Order"]).as_deref(), Some("Reply<shop.Order>"));
    assert_eq!(reply(&["shop.Order", "String"]).as_deref(), Some("Reply<shop.Order>"));
    assert_eq!(reply(&["_"]), None);
    let cell = |reader: &str, given: &[&str]| created(reader, KOTLIN, KOTLIN_CELL, "Cell", given);
    assert_eq!(cell(KOTLIN, &["shop.Order", "shop.Id"]).as_deref(), Some("Cell<shop.Order, shop.Id>"));
    assert_eq!(cell(KOTLIN, &["key=shop.Id", "value=String"]).as_deref(), Some("Cell<kotlin.String, shop.Id>"));
    assert_eq!(cell(JAVA, &["int", "shop.Id", "String"]).as_deref(), Some("Cell<kotlin.Int, shop.Id>"));
    assert_eq!(created(KOTLIN, KOTLIN, KOTLIN_CELL, "Plain", &["Int"]), None);

    let record = "record Pair<A, B>(A a, B b) { }\n";
    assert_eq!(created(JAVA, JAVA, record, "Pair", &["shop.Order", "char"]).as_deref(), Some("Pair<shop.Order, java.lang.Character>"));
    let lombok = "import lombok.*;\n@Value\n@AllArgsConstructor(staticName = \"of\")\nclass Box<T> { T value; }\n";
    assert_eq!(told(JAVA, JAVA, lombok, "Box", &called("of", &["shop.Order"])).as_deref(), Some("Box<shop.Order>"));
    let lombok = "import lombok.*;\n@Value\nclass Box<T> { T value; }\n";
    assert_eq!(created(JAVA, JAVA, lombok, "Box", &["shop.Order"]).as_deref(), Some("Box<shop.Order>"));
}

/// Looking for the types of the values is left out where they tell nothing.
#[test]
fn the_values_are_asked_for_only_where_they_tell_something() {
    let depends = |language_id: &str, source: &str, step: &MemberStep| {
        member_depends_on_arguments(language_id, &parse(language_id, source), source, "Reply", step)
    };
    let java = |name: &str, given: &[&str]| depends(JAVA, JAVA_REPLY, &called(name, given));
    assert!(java("ok", &["_"]) && java("turned", &["->_"]) && java("pick", &["_"]) && java("any", &["_", "_"]));
    assert!(!java("orElse", &["_"]) && !java("empty", &[]) && !java("missing", &["_"]));
    let creation = |source: &str| depends(JAVA, source, &MemberStep { kind: StepKind::Creation, ..called("Reply", &["_"]) });
    assert!(creation(JAVA_REPLY) && !creation("class Reply { Reply(int code) { } }\n"));
    let written = MemberStep { type_arguments: vec!["shop.Order".to_string()], ..called("any", &["_"]) };
    assert!(!depends(JAVA, JAVA_REPLY, &written));
}

/// The step before `.HERE`, and the types of the values it is given.
fn last_step(language_id: &str, body: &str) -> (Option<MemberStep>, Vec<String>) {
    let source = match language_id {
        JAVA => format!("package shop;\nimport api.*;\nclass Till {{\n    static class Line {{ }}\n    void run(Order order, boolean is) {{ {body}.HERE; }}\n}}\nclass Own<T> {{ Own(T one) {{ }} }}\nclass Plain {{ Plain(int one) {{ }} }}\n"),
        _ => format!("package shop\nclass Line\nclass Own<T>(val one: T)\nclass Plain(val one: Int)\nfun run(order: Order, on: Boolean) {{ {body}.HERE }}\n"),
    };
    let tree = parse(language_id, &source);
    let mut found = receiver_type(language_id, &tree, &source, source.find(".HERE").unwrap(), "").unwrap();
    let step = found.steps.pop();
    let given = step.iter().flat_map(|step| &step.given);
    let types = given.map(|given| argument_type(language_id, &tree, &source, given.range.clone()).map_or("?".to_string(), |type_| type_.type_name));
    (step.clone(), types.collect())
}

#[test]
fn a_creation_without_type_arguments_is_told_by_what_it_is_given() {
    let creates = |language_id: &str, body: &str| last_step(language_id, body).0.is_some_and(|step| step.kind == StepKind::Creation);
    assert!(creates(JAVA, "new Reply<>(order)") && creates(JAVA, "new Reply< >(order)") && creates(JAVA, "new Own<>(order)"));
    assert!(creates(JAVA, "(is ? new Reply<>(order) : null)"));
    for body in ["new Reply<Order>(order)", "new Reply(order)", "new Reply<>()", "new Plain<>(1)", "(is ? new Reply<>(order) : new Reply<>(1))"] {
        assert!(!creates(JAVA, body), "{body}");
    }
    assert!(creates(KOTLIN, "Reply(order)") && creates(KOTLIN, "Own(order)") && creates(KOTLIN, "api.Reply(order)"));
    for body in ["Reply<Order>(order)", "Reply()", "Plain(1)"] {
        assert!(!creates(KOTLIN, body), "{body}");
    }
    // What a variable or a member is set to counts as well.
    assert!(creates(JAVA, "var reply = new Reply<>(order); reply") && creates(KOTLIN, "val reply = Reply(order); reply"));
    let holder = "class Holder {\n    val reply = Reply(1)\n    val written: Reply<Int> = Reply(1)\n    fun made() = Reply(1)\n}\n";
    let told = |step: &MemberStep| member_type(KOTLIN, KOTLIN, &parse(KOTLIN, holder), holder, "Holder", step).unwrap();
    for step in [MemberStep { arguments: None, ..call("reply") }, call("made")] {
        assert!(told(&step).steps.iter().any(|step| step.kind == StepKind::Creation), "{}", step.name);
    }
    assert_eq!(told(&MemberStep { arguments: None, ..call("written") }).type_name, "Reply<kotlin.Int>");
    assert_eq!(last_step(JAVA, "new Reply<>(order, 1)").1, ["Order", "int"]);
    let (step, types) = last_step(KOTLIN, "Reply(message = \"a\", data = order)");
    let names: Vec<String> = step.unwrap().given.into_iter().filter_map(|given| given.name).collect();
    assert_eq!((names, types), (vec!["message".to_string(), "data".to_string()], vec!["String".to_string(), "Order".to_string()]));
}

#[test]
fn type_arguments_written_in_a_call_go_with_it() {
    for (language_id, body, name, expected) in [
        (JAVA, "Reply.<Order>empty()", "empty", &["Order"][..]),
        (JAVA, "Reply.<Line, List<Integer>>both(1, 2)", "both", &["shop.Till.Line", "java.util.List<java.lang.Integer>"]),
        (JAVA, "order.reply().<Line> with(1)", "with", &["shop.Till.Line"]),
        (JAVA, "Reply.empty()", "empty", &[]),
        (KOTLIN, "Reply.empty<Line>()", "empty", &["shop.Line"]),
        (KOTLIN, "order.with<Int>(1)", "with", &["kotlin.Int"]),
        (KOTLIN, "order.with(1)", "with", &[]),
        (KOTLIN, "order.lines[0]", "get", &[]),
    ] {
        let step = last_step(language_id, body).0.unwrap();
        assert_eq!((step.name.as_str(), step.type_arguments), (name, expected.iter().map(|name| name.to_string()).collect()), "{body}");
    }
}

/// What the lambda's parameter before `.HERE` is by the declarations of
/// `source`, the call being of a member of `type_name`.
fn lambda_parameter(language_id: &str, source: &str, type_name: &str, body: &str) -> Option<String> {
    let written = match language_id {
        JAVA => format!("package shop;\nimport api.*;\nclass Till {{\n    void run(Reply<Order> reply) {{ {body}; }}\n}}\n"),
        _ => format!("package shop\nimport api.*\nfun run(reply: Reply<Order>) {{ {body} }}\n"),
    };
    let tree = parse(language_id, &written);
    let mut found = receiver_type(language_id, &tree, &written, written.find(".HERE").unwrap(), "")?;
    let step = found.steps.remove(0);
    assert!(matches!(step.kind, StepKind::LambdaParameter(_)), "{body}: {step:?}");
    let declared = parse(language_id, source);
    let mut taken = member_type(language_id, language_id, &declared, source, type_name, &step)?;
    // An interface of the source tells the rest.
    while !taken.steps.is_empty() {
        let step = taken.steps.remove(0);
        taken = member_type(language_id, language_id, &declared, source, &taken.type_name, &step)?;
    }
    Some(taken.type_name)
}

#[test]
fn a_lambdas_parameter_is_what_the_projects_method_gives_it() {
    let reply = "package api;
import java.util.function.*;
class Reply<T> {
    void each(Consumer<? super T> by) { }
    <R> Reply<R> turned(Function<T, R> by) { return null; }
    <R> R folded(R first, BiFunction<R, T, R> by) { return first; }
    void ruled(Rule<T> rule) { }
    void ruled(int times, Rule<T> rule) { }
    void counted(IntRule rule) { }
    void either(Consumer<T> by) { }
    void either(BiConsumer<Line, T> by) { }
    void same(Consumer<T> by) { }
    void same(Function<T, Line> by) { }
    void differ(Consumer<T> by) { }
    void differ(Predicate<Line> by) { }
    static <E> void with(Class<E> type, Consumer<E> by) { }
}
interface Rule<V> {
    int LIMIT = 1;
    default void none() { }
    static void any() { }
    boolean test(V value);
}
interface IntRule { boolean test(Line line, int at); }
";
    for (body, expected) in [
        ("reply.each(o -> o.HERE)", Some("Order")),
        ("reply.each((o) -> { o.HERE; })", Some("Order")),
        ("reply.turned(o -> o.HERE)", Some("Order")),
        ("reply.folded(1, (sum, o) -> o.HERE)", Some("Order")),
        ("reply.ruled(o -> o.HERE)", Some("Order")),
        ("reply.ruled(2, o -> o.HERE)", Some("Order")),
        ("reply.counted((line, at) -> line.HERE)", Some("Line")),
        ("reply.counted(line -> line.HERE)", None),
        ("reply.either(o -> o.HERE)", Some("Order")),
        ("reply.either((line, o) -> line.HERE)", Some("Line")),
        ("reply.same(o -> o.HERE)", Some("Order")),
        ("reply.differ(o -> o.HERE)", None),
        ("Reply.with(null, e -> e.HERE)", None),
        ("reply.missing(o -> o.HERE)", None),
    ] {
        assert_eq!(lambda_parameter(JAVA, reply, "Reply<shop.Order>", body).as_deref(), expected, "{body}");
    }

    let reply = "package api
class Reply<T>(val data: T) {
    fun each(times: Int = 1, by: (T) -> Unit) { }
    fun both(by: (at: Int, T) -> Unit) { }
    fun ruled(rule: Rule<T>) { }
    fun <R> folded(first: R, by: ((R, T) -> R)?): R = first
}
fun interface Rule<V> {
    fun none() { }
    fun test(value: V): Boolean
}
";
    for (body, expected) in [
        ("reply.each { it.HERE }", Some("Order")),
        ("reply.each(2) { o -> o.HERE }", Some("Order")),
        ("reply.each({ o -> o.HERE })", Some("Order")),
        ("reply.each(by = { it.HERE })", Some("Order")),
        ("reply.both { at, o -> o.HERE }", Some("Order")),
        ("reply.both { at, o -> at.HERE }", Some("Int")),
        ("reply.both { it.HERE }", None),
        ("reply.ruled { it.HERE }", Some("Order")),
        ("reply.folded(1) { sum, o -> o.HERE }", Some("Order")),
    ] {
        assert_eq!(lambda_parameter(KOTLIN, reply, "Reply<shop.Order>", body).as_deref(), expected, "{body}");
    }
}

/// Where no declaration tells, a method that no one knows gives what the value
/// holds, as before.
#[test]
fn a_lambdas_parameter_is_else_what_its_place_says() {
    let otherwise = |language_id: &str, body: &str| {
        let source = match language_id {
            JAVA => format!("package shop;\nclass Till {{\n    void run(Order order) {{ {body}; }}\n}}\n"),
            _ => format!("package shop\nfun run(order: Order) {{ {body} }}\n"),
        };
        let found = receiver_type(language_id, &parse(language_id, &source), &source, source.find(".HERE").unwrap(), "").unwrap();
        let names = |steps: Vec<MemberStep>| steps.into_iter().map(|step| step.name).collect::<Vec<_>>();
        let of_lambda = found.steps.iter().rev().find_map(|step| match &step.kind {
            StepKind::LambdaParameter(parameter) => Some(parameter.otherwise.clone().map(names)),
            _ => None,
        });
        of_lambda.unwrap_or_else(|| Some(names(found.steps)))
    };
    let names = |names: &[&str]| Some(names.iter().map(|name| name.to_string()).collect::<Vec<_>>());
    assert_eq!(otherwise(JAVA, "order.lines.forEach(line -> line.HERE)"), names(&["iterator", "next"]));
    assert_eq!(otherwise(KOTLIN, "order.lines.map { it.HERE }"), names(&["iterator", "next"]));
    assert_eq!(otherwise(KOTLIN, "order.lines.getOrElse(1) { it.HERE }"), None);
    // On nothing, it holds nothing.
    assert_eq!(otherwise(JAVA, "each(line -> line.HERE)"), None);
    assert_eq!(otherwise(KOTLIN, "each { it.HERE }"), None);
    // What a stream sorts by.
    assert_eq!(otherwise(JAVA, "order.lines.stream().sorted(Comparator.comparing(line -> line.HERE))"), names(&["lines", "stream", "iterator", "next"]));
}

/// What the constructor of a type of the project's gives a lambda, by its
/// declaration.
#[test]
fn a_lambdas_parameter_is_what_the_constructor_gives_it() {
    let source = "package api;
import java.util.function.*;
class Reply<T> {
    Reply(T first, Consumer<T> by) { }
    Reply(Function<Integer, Order> by) { }
    static class Part { Part(Consumer<Line> by) { } }
}
";
    for (body, expected) in [
        ("new Reply<Line>(line, o -> o.HERE)", Some("Line")),
        ("new Reply<>(1, o -> o.HERE)", None),
        ("new Reply<>(n -> n.HERE)", Some("Integer")),
        ("new Reply<Line>(n -> { n.HERE })", Some("Integer")),
        ("new Reply<>(1, 2, o -> o.HERE)", None),
        ("new Reply.Part(o -> o.HERE)", Some("Line")),
        ("new api.Reply<Line>(line, o -> o.HERE)", Some("Line")),
        ("} } class Page extends Reply<Line> { Page(Line line) { super(line, o -> o.HERE)", Some("Line")),
        ("} } class Page extends Reply<Line> { Page() { super(n -> n.HERE)", Some("Integer")),
    ] {
        assert_eq!(given_by_constructor(JAVA, source, body).as_deref(), expected, "{body}");
    }
    let source = "package api
class Reply<T>(val first: T, by: (T) -> Unit)
class Page(title: String = \"\", by: Page.(Int) -> Unit)
open class Held<T>(by: (T) -> Unit) { class Part(by: Part.(Line) -> Unit) }
fun interface Rule { fun check(order: Order): Boolean }
class Both<A, B>(by: (B) -> Unit)
";
    for (body, expected) in [
        ("Reply<Line>(line) { it.HERE }", Some("Line")),
        ("Reply<Line>(line, { o -> o.HERE })", Some("Line")),
        ("Page { it.HERE }", Some("Int")),
        ("Page { this.HERE }", Some("Page")),
        ("Rule { it.HERE }", Some("Order")),
        ("Held<Line> { it.HERE }", Some("Line")),
        ("Held<Line>({ it.HERE })", Some("Line")),
        ("Held<Line> { this.HERE }", Some("Till")),
        ("Rule { order -> order.HERE }", Some("Order")),
        ("Rule { a, b -> a.HERE }", None),
        ("Held.Part { it.HERE }", Some("Line")),
        ("Held.Part { this.HERE }", Some("Held.Part")),
        ("api.Held<Line> { it.HERE }", Some("Line")),
        ("} } class Mine : Held<Line>({ it.HERE }) { init {", Some("Line")),
        ("object : Held<Line>({ o -> o.HERE }) { }", Some("Line")),
        ("} } class Mine : Held<Line> { constructor() : super({ it.HERE }) {", Some("Line")),
        ("} } interface Own { fun go(a: Order) }; class Mine : Own, Held<Line> { constructor() : super({ it.HERE }) {", Some("Line")),
        ("run(Held<Line> { it.HERE })", Some("Line")),
        ("run(Both<Int, Line> { it.HERE })", Some("Line")),
        ("run(1, Both<Int, Line>({ it.HERE }))", Some("Line")),
    ] {
        assert_eq!(given_by_constructor(KOTLIN, source, body).as_deref(), expected, "{body}");
    }
}

/// The constructors of the type around, called by an enum's constants and by
/// `this(..)`.
#[test]
fn a_lambdas_parameter_is_what_the_constructor_of_the_type_around_gives_it() {
    for (language_id, source) in [
        (JAVA, "package shop;\nenum Sum { ADD(1, o -> o.HERE); private Sum(int at, Consumer<Order> by) { } }\n"),
        (JAVA, "package shop;\nenum Sum { ADD(1, o -> o.HERE) { void run() { } }; Sum(int at, Consumer<Order> by) { } }\n"),
        (JAVA, "package shop;\nclass Sum { Sum() { this(1, o -> o.HERE); } private Sum(int at, Consumer<Order> by) { } }\n"),
        (JAVA, "package shop;\nclass Shop { static class Sum { Sum() { this(1, o -> o.HERE); } Sum(int at, Consumer<Order> by) { } } }\n"),
        (KOTLIN, "package shop\nenum class Sum(at: Int, by: (Order) -> Unit) { ADD(1, { it.HERE }) }\n"),
        (KOTLIN, "package shop\nenum class Sum(val by: (Order) -> Unit) { ADD({ o -> o.HERE }) { } }\n"),
        (KOTLIN, "package shop\nclass Sum(at: Int, by: (Order) -> Unit) { constructor() : this(1, { it.HERE }) }\n"),
        (KOTLIN, "package shop\nclass Sum private constructor(at: Int, by: Order.() -> Unit) { constructor() : this(1, { this.HERE }) }\n"),
    ] {
        let source = source.replace("package shop;\n", "package shop;\nimport java.util.function.Consumer;\n");
        let tree = parse(language_id, &source);
        let found = receiver_type(language_id, &tree, &source, source.find(".HERE").unwrap(), "").expect(&source);
        let found = with_this_told(language_id, &tree, &source, found).swap_remove(0);
        let given = member_type(language_id, language_id, &tree, &source, &found.type_name, &found.steps[0]);
        assert_eq!(given.map(|given| given.type_name).as_deref(), Some("Order"), "{source} {found:?}");
    }
}

/// The type before `.HERE` in `body`, in a lambda given to the constructor of a
/// type that `source` declares.
fn given_by_constructor(language_id: &str, source: &str, body: &str) -> Option<String> {
    let written = match language_id {
        JAVA => format!("package shop;\nimport api.*;\nclass Till {{\n    void run(Line line) {{ {body}; }}\n}}\n"),
        _ => format!("package shop\nimport api.*\nclass Till {{\n    fun run(line: Line) {{ {body} }}\n}}\n"),
    };
    let tree = parse(language_id, &written);
    let found = receiver_type(language_id, &tree, &written, written.find(".HERE").unwrap(), "")?;
    let found = ReceiverType::first_of(with_this_told(language_id, &tree, &written, found))?;
    // Of a function given no `this`, it is the type around.
    if let Some(around) = found.otherwise.as_ref().filter(|_| body.contains("this")) {
        let declared = parse(language_id, source);
        let given = member_type(language_id, language_id, &declared, source, &found.type_name, &found.steps[0]);
        return Some(given.map_or_else(|| (**around).clone().each().last().unwrap().type_name.clone(), |given| given.type_name));
    }
    let declared = parse(language_id, source);
    let type_name = found.type_name.split('<').next().unwrap().split('.').next_back().unwrap();
    assert!(source.contains(type_name), "{body}: {found:?}");
    let taken = member_type(language_id, language_id, &declared, source, &found.type_name, &found.steps[0])?;
    Some(taken.type_name)
}

/// `compareBy` compares what the function it is given to is called on.
#[test]
fn what_is_compared_is_what_the_collection_holds() {
    let steps = |body: &str| {
        let source = format!("package shop\nfun run(orders: Orders) {{ {body} }}\n");
        let found = receiver_type(KOTLIN, &parse(KOTLIN, &source), &source, source.find(".HERE").unwrap(), "").unwrap_or_else(|| panic!("{body}"));
        found.steps.into_iter().map(|step| step.name).collect::<Vec<_>>()
    };
    assert_eq!(steps("orders.lines.sortedWith(compareBy { it.HERE })"), ["lines", "iterator", "next"]);
    assert_eq!(steps("orders.lines.sortedWith(compareByDescending { line -> line.HERE })"), ["lines", "iterator", "next"]);
    assert_eq!(steps("orders.lines.maxWith(compareBy({ it.name }, { it.HERE }))"), ["lines", "iterator", "next"]);
    // One that says what it compares.
    assert_eq!(steps("orders.lines.sortedWith(compareBy<Line> { it.HERE })"), ["compareBy"]);
    assert_eq!(steps("val by = compareBy { it.HERE }"), ["compareBy"]);
}
