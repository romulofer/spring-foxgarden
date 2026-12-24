use super::*;
use tree_sitter::{InputEdit, Parser, Point, Tree};

fn parser() -> Parser {
    let mut parser = Parser::new();
    parser.set_language(&LANGUAGE.into()).expect("a bundled grammar must load");
    parser
}

fn parse(source: &str) -> Tree {
    parser().parse(source, None).unwrap()
}

/// The table is the one this knows how to read: a grammar generated anew would
/// silently bring the errors back.
#[test]
fn the_grammars_table_is_read() {
    assert!(patched().is_some());
}

#[test]
fn the_last_member_of_a_class_needs_nothing_after_it() {
    for source in [
        "class Own { val stock = 1 }",
        "class Own { val stock = 1}",
        "class Own { fun a() = 1 }",
        "class Own { fun a() { } }",
        "class Own { fun a() }",
        "class Own { val a = 1; val b = 2 }",
        "class Own { val a = 1 /* one */ }",
        "class Own { val a: Int get() = 1 }",
        "class Own { init { go() } }",
        "class Own { constructor(a: Int) : this() }",
        "class Own {\n    companion object { const val LIMIT = 3 }\n    val a = 1\n}",
        "class Own { class Inner { val a = 1 } }",
        "class Own {\n    val a = 1 }",
        "interface Named { val name: String }",
        "sealed interface Reply { data object None : Reply }",
        "enum class Color { RED, BLUE; val shade = 1 }",
        "enum class Color { RED { override fun a() = 1 }, BLUE { override fun a() = 2 } }",
        "val own = object : Named { override val name = \"own\" }",
    ] {
        let tree = parse(source);
        assert!(!tree.root_node().has_error(), "{source}: {}", tree.root_node().to_sexp());
    }
}

/// The tree is the one a line break before the `}` gives.
#[test]
fn a_class_on_one_line_reads_like_one_on_many() {
    let one = parse("class Own { val stock = 1; fun a() = stock }").root_node().to_sexp();
    let many = parse("class Own {\n    val stock = 1\n    fun a() = stock\n}").root_node().to_sexp();
    assert_eq!(one, many);
}

/// A member ends where it is written, not at the `}`.
#[test]
fn a_member_does_not_take_the_spaces_after_it() {
    let source = "class Own { val stock = 1   }";
    let tree = parse(source);
    let mut members = Vec::new();
    fg_extension::walk_tree(tree.root_node(), |node, _| {
        if node.kind() == "property_declaration" {
            members.push(&source[node.byte_range()]);
        }
        fg_extension::Walk::Descend
    });
    assert_eq!(members, ["val stock = 1"]);
}

/// What the grammar's own scanner reads past before it gives up is no end of a
/// member: here the `?` of a type and the line break after it.
#[test]
fn a_nullable_type_before_the_end_of_a_class_is_read_as_before() {
    for source in ["class Own {\n    fun a() = b as Order?\n}\n", "class Own {\n    fun a() = b as (() -> Unit)?\n}\n"] {
        assert!(!parse(source).root_node().has_error(), "{source}");
    }
}

#[test]
fn what_is_wrong_stays_an_error() {
    for source in ["class Own { val }", "class Own { val a = }", "class Own { val a = 1 val b = 2 }", "class Own { val a = 1"] {
        assert!(parse(source).root_node().has_error(), "{source}");
    }
}

#[test]
fn an_edit_that_joins_the_lines_is_followed() {
    let (before, after) = ("class Own {\n    val a = 1\n}\n", "class Own {\n    val a = 1 }\n");
    let at = before.find("\n}").unwrap();
    let mut parser = parser();
    let mut tree = parser.parse(before, None).unwrap();
    tree.edit(&InputEdit {
        start_byte: at,
        old_end_byte: at + 1,
        new_end_byte: at + 1,
        start_position: Point::new(1, 13),
        old_end_position: Point::new(2, 0),
        new_end_position: Point::new(1, 14),
    });
    let edited = parser.parse(after, Some(&tree)).unwrap();
    assert_eq!(edited.root_node().to_sexp(), parse(after).root_node().to_sexp());
    assert!(!edited.root_node().has_error());
}

#[test]
fn the_name_of_a_modifier_may_name_something_else() {
    for source in [
        "fun a() {\n    open(\"Items\")\n}",
        "fun a() {\n    b()\n    open(\"Items\")\n}",
        "fun a() {\n    open = true\n    inner.go()\n    data[1] = 2\n}",
        "fun a() = b.let { external -> external.c() }",
        "fun a() = b.let { override ->\n    override.c()\n}",
        "fun a() = b.map { value, inner -> value + inner }",
        "fun a(open: Int, value: Int) = open + value",
        "fun a() { if (open) close() else open() }",
        "fun a() { open { b() } }",
        "fun a() { while (b < out.size) { } }",
        "fun a() { while (b + 1 < c && d < out) { } }",
        "fun a() { open\n}",
        "fun a(dynamic: Dynamic) = when (dynamic?.type) { else -> dynamic.type }",
        "fun a() { val dynamic = pool.get() ?: b() }",
        "val a: dynamic = 1",
    ] {
        let tree = parse(source);
        assert!(!tree.root_node().has_error(), "{source}: {}", tree.root_node().to_sexp());
    }
}

#[test]
fn a_modifier_before_a_declaration_is_one() {
    for source in [
        "open class A",
        "private\n\nfun a() = 1",
        "internal /* one */ val a = 1",
        "public // one\nval a = 1",
        "open @Deprecated(\"\") fun a() = 1",
        "inline fun <T> a(crossinline by: () -> T, noinline of: () -> T) = 1",
        "class A private constructor(private val a: Int, vararg val b: Int)",
        "value class `A B`(val a: Int)",
        "data object A",
        "class A : B<out C> { private val a: List<out (Int) -> Int>? = null }",
        "class A { private var a: suspend () -> Unit = { } }",
        "class A { override operator fun plus(a: Int) = 1 }",
        "class A { protected abstract infix fun a(b: Int) }",
    ] {
        let tree = parse(source);
        let mut has_modifiers = false;
        fg_extension::walk_tree(tree.root_node(), |node, _| {
            has_modifiers |= node.kind() == "modifiers";
            fg_extension::Walk::Descend
        });
        assert!(has_modifiers && !tree.root_node().has_error(), "{source}: {}", tree.root_node().to_sexp());
    }
}

#[test]
fn an_accessor_may_follow_a_semicolon() {
    for source in [
        "class A { var a = 1; private set }",
        "class A {\n    var a = 1; private set\n    val b = 2\n}",
        "class A {\n    var a: Int = 1; internal set(value) { field = value }\n}",
        "class A { val a: Int; get() = 1 }",
        "class A {\n    var a: Int get() = b.a ; set(value) { b.a = value }\n    val c = 1\n}",
        "class A {\n    var a: Int; get() = b.a; set(value) { b.a = value }\n}",
        "class A { val a = 1; private val b = 2 }",
        "class A { val a = 1; fun set() = 1 }",
        "fun a() { val b = 1; set(2) }",
        "fun a() { val b = 1; b.go() }",
    ] {
        let tree = parse(source);
        assert!(!tree.root_node().has_error(), "{source}: {}", tree.root_node().to_sexp());
    }
    let tree = parse("fun a() { val b = 1; set(2) }").root_node().to_sexp();
    assert!(tree.contains("call_expression"), "{tree}");
}

#[test]
fn a_modifier_may_stand_between_an_annotation_and_the_constructor() {
    for source in [
        "class A\n@Inject\nprivate constructor(val a: Int)",
        "class A\n@Inject\n@JvmOverloads\npublic constructor(val a: Int) : B()",
        "class A\n@Named(\"b c\")\ninternal constructor(val a: Int)",
        "class A\n@Inject private constructor(val a: Int)",
        "class A\n@Inject\nconstructor(val a: Int)",
        "class A {\n    class B\n    internal constructor(val a: Int) {\n        val b = 1\n    }\n}",
        "class A {\n    val a = 1\n    internal constructor(b: Int) : this()\n}",
        "class A\n@Inject\nprivate class B",
        "class A\n@Inject\nfun b() = 1",
    ] {
        let tree = parse(source);
        assert!(!tree.root_node().has_error(), "{source}: {}", tree.root_node().to_sexp());
    }
}

#[test]
fn another_catch_may_stand_on_its_own_line() {
    for source in [
        "fun a() {\n    try { b() } catch (e: C) { d() }\n    catch (e: E) { d() }\n    catch (e: F) { d() }\n    finally { d() }\n    b()\n}",
        "fun a() {\n    b()\n    b()\n    \n\n    catchAll(1)\n}",
    ] {
        let tree = parse(source);
        assert!(!tree.root_node().has_error(), "{source}: {}", tree.root_node().to_sexp());
    }
}

#[test]
fn a_comma_may_follow_the_last_type_parameter() {
    for source in [
        "interface A<\n    B : C<out D>,\n    E : F,\n>",
        "interface A<B : C,>",
        "fun <A, B,> a(b: Int,) = c<A, B>(b,)",
        "val a = \"\"\"one, > two\"\"\"",
        "fun a() = b(1, 2 > 1)",
    ] {
        let tree = parse(source);
        assert!(!tree.root_node().has_error(), "{source}: {}", tree.root_node().to_sexp());
    }
}

/// `open` is a modifier until what comes after it is typed, and the token before
/// the edit must not be used again.
#[test]
fn a_word_turns_into_a_name_as_what_follows_is_typed() {
    let start = "fun a() {\n    open ";
    let end = "\n    b()\n}\n";
    let mut parser = parser();
    let mut typed = String::new();
    let mut tree = parser.parse(format!("{start}{end}"), None).unwrap();
    for c in "= true".chars() {
        let at = start.len() + typed.len();
        typed.push(c);
        let column = at - start.find("    open").unwrap();
        tree.edit(&InputEdit {
            start_byte: at,
            old_end_byte: at,
            new_end_byte: at + 1,
            start_position: Point::new(1, column),
            old_end_position: Point::new(1, column),
            new_end_position: Point::new(1, column + 1),
        });
        let source = format!("{start}{typed}{end}");
        tree = parser.parse(&source, Some(&tree)).unwrap();
        assert_eq!(tree.root_node().to_sexp(), parse(&source).root_node().to_sexp(), "{source}");
    }
    assert!(!tree.root_node().has_error());
}
