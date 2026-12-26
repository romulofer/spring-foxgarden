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

#[test]
fn an_annotated_setter_may_follow_an_expression() {
    for source in [
        "class A {\n    var a: Int\n        get() = b\n        @Inject set(c) { b = c }\n    val d = 1\n}",
        "class A {\n    var a: Int\n        get() = b.c\n        @Named(\"d e\")\n        @Inject\n        set(c) { b = c }\n}",
        "class A {\n    var a: Int\n        get() { return b }\n        @Inject set(c) { b = c }\n}",
        "class A {\n    val a: Int\n        get() = b\n    @Inject fun set(c: Int) { }\n}",
        "class A {\n    val a: Int\n        get() = b\n    @Inject val c = 1\n}",
        "var a: Int\n    get() = b\n    @Inject set(c) { b = c }",
    ] {
        let tree = parse(source);
        assert!(!tree.root_node().has_error(), "{source}: {}", tree.root_node().to_sexp());
    }
}

#[test]
fn a_collection_may_be_empty() {
    for source in [
        "@Uses(names = [])\nclass A",
        "@Uses([ ], [B::class])\nclass A",
        "annotation class A(val names: Array<String> = [])",
        "@Uses(names = [\n])\nclass A",
    ] {
        let tree = parse(source);
        assert!(!tree.root_node().has_error(), "{source}: {}", tree.root_node().to_sexp());
    }
    let tree = parse("fun a() {\n    b[]\n    c()\n}").root_node().to_sexp();
    assert!(tree.contains("index_expression"), "after an expression it is as before: {tree}");
}

#[test]
fn a_string_may_say_how_many_dollars_a_value_takes() {
    for source in [
        "val a = $$\"cost: $1, $$total\"",
        "val a = $$$\"\"\"\n{ \"$id\": \"$$$id\", \"b\": \"$$${b.c}\" }\n\"\"\"",
        "fun a() {\n    b($$\"c\")\n    c(d, $$\"\"\"$e\"\"\")\n}",
        "val a = \"$b $$ $\" + \"$\"",
        "val a = \"\"\"$b $$ $\"\"\" + \"\"\"$\"\"\"",
        "val a = b(' ', '$', '\\t', \" \")",
        "val a = \"${b}$$c${\"$d\"}\"",
    ] {
        let tree = parse(source);
        assert!(!tree.root_node().has_error(), "{source}: {}", tree.root_node().to_sexp());
    }
    assert!(parse("val a = $b").root_node().has_error());
}

#[test]
fn what_a_function_type_and_a_function_are_told_with() {
    for source in [
        "fun a(b: @Composable (() -> Unit) = {}) { }",
        "fun a(b: @Composable (() -> Unit)? = null, c: @Composable (B.() -> Unit) = { }) { }",
        "fun a(b: @Composable () -> Unit = {}, c: @A B) { }",
        "val a = @Suppress(\"b\") (c + d)",
        "context(logger: Logger)\nfun run() {}",
        "package a\n\nfun b() { }\n\ncontext(logger: Logger, _: B<C>)\nprivate val run: Int get() = 1",
        "class A {\n    val b = 1\n    context(logger: Logger) fun run() { context(logger) { c() } }\n}",
        "fun a() {\n    context(b)\n    context(C::class)\n    c()\n}",
        "class A : B {\n    private inner class C\n        (d: E) : F {\n        val a = 1\n    }\n}",
        "class A\nfun b() = 1",
        "val a: Int\n@Deprecated(\"Use b(c) { } now\")\nfun d() = 1",
        "class A {\n    val a: Int\n        get() = b\n\n    @Deprecated(\"Use 'val a = b(c) { }' instead.\")\n    inline fun <T> C.d() = 1\n}",
        "val a: Int\n    @Deprecated(\"a) b\") get() = 1",
    ] {
        let tree = parse(source);
        assert!(!tree.root_node().has_error(), "{source}: {}", tree.root_node().to_sexp());
    }
}

#[test]
fn a_statement_may_start_after_a_comment() {
    for source in [
        "val a = 1\n/* b */ val c = 1",
        "fun a() {\n    var b: String\n    /* c */run {\n    }\n}",
        "class A {\n    val b = 1\n    /* c */ private val d = 1\n    /** e */\n    val e = 1\n}",
        "class A {\n    val b: Int\n        /* c */ get() = 1\n}",
        "fun a() = b\n    /* c */ .c()\n    /* d */\n    .d()",
        "fun a() {\n    if (b) c()\n    /* d */ else d()\n}",
        "fun a() {\n    b()\n    /* c */\n    /* d */\n    d()\n    /* e */ }",
        "fun a() {\n    b()\n    /* c */ // d\n    d()\n}",
        "fun a(\n    /* b */ b: Int,\n    /* c */ c: Int,\n) { }",
    ] {
        let tree = parse(source);
        assert!(!tree.root_node().has_error(), "{source}: {}", tree.root_node().to_sexp());
    }
}

#[test]
fn a_branch_may_ask_for_more() {
    for source in [
        "val a = when (b) { is Int if b > 3 -> 1; else -> 0 }",
        "val a = when (b) {\n    is C<D> if b.c() -> 1\n    is E if (b.d) -> if (c) 1 else 2\n    F.G if c -> 3\n    else -> 0\n}",
        "fun a(b: Int) {\n    val c: Int\n    if (b > 1) c()\n    b.c\n    if (b) c() else if (c) d()\n    val d = b ?: if (c) 1 else 2\n    e { if (b) c }\n    return if (b) c else d\n}",
    ] {
        let tree = parse(source);
        assert!(!tree.root_node().has_error(), "{source}: {}", tree.root_node().to_sexp());
    }
}

#[test]
fn a_lambda_may_start_with_a_value_in_parentheses() {
    for source in [
        "fun a() {\n    e {\n        (b).c\n    }\n}",
        "fun a() = e { (b).c() }",
        "fun a() = e { (b) }",
        "fun a() = e { (b) -> b }",
        "fun a() = e { (b), c -> b }",
        "fun a() = e { (b, c) -> b }",
        "fun a() = e { (b as C).c }",
        "fun a() { (b).c() }",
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

#[test]
fn a_name_after_a_dollar_in_a_string_is_a_value() {
    let names = |source: &str| {
        let tree = parse(source);
        assert!(!tree.root_node().has_error(), "{source}");
        let mut names = Vec::new();
        fg_extension::walk_tree(tree.root_node(), |node, _| {
            if node.kind() == "interpolation" {
                names.push(source[node.byte_range()].to_string());
            }
            fg_extension::Walk::Descend
        });
        names.join(" ")
    };
    assert_eq!(names("val a = \"$b\""), "$b");
    assert_eq!(names("val a = \"in $b, $c.d $$e_1f: ${g.h}$i\""), "$b $c $e_1f ${g.h} $i");
    assert_eq!(names("val a = \"$value $this $é\""), "$value $this $é", "a keyword's name too");
    assert_eq!(names("val a = \"$ b $1 $\" + \"b\""), "");
    assert_eq!(names("val a = \"\\$b\""), "", "escaped");
    assert_eq!(names("val a = \"${\"$b\"}\""), "${\"$b\"} $b");
    assert_eq!(names("val a = \"\"\"in $b\"\"\""), "$b");
}

/// The token before the one that is edited is not read again.
#[test]
fn a_name_in_a_string_is_still_one_after_an_edit() {
    let mut parser = parser();
    let (old, new) = ("val a = \"in $b, c\"", "val a = \"in $bcd, c\"");
    let mut tree = parser.parse(old, None).unwrap();
    let at = old.find(", c").unwrap();
    let point = |column: usize| Point { row: 0, column };
    tree.edit(&InputEdit {
        start_byte: at, old_end_byte: at, new_end_byte: at + 2, start_position: point(at), old_end_position: point(at), new_end_position: point(at + 2),
    });
    let edited = parser.parse(new, Some(&tree)).unwrap();
    assert_eq!(edited.root_node().to_sexp(), parser.parse(new, None).unwrap().root_node().to_sexp());
    assert!(edited.root_node().to_sexp().contains("(interpolation (identifier))"));
}

/// A gap that only another grammar would fill: such an error is not marked.
#[test]
fn a_loop_that_is_a_branch_is_no_error_to_mark() {
    let first_error = |source: &str| {
        let mut found = None;
        fg_extension::walk_tree(parse(source).root_node(), |node, _| {
            if found.is_none() && (node.is_error() || node.is_missing()) {
                found = Some(node.byte_range());
            }
            fg_extension::Walk::Descend
        });
        found.unwrap_or_else(|| panic!("read: {source}"))
    };
    let told = |body: &str| {
        let source = format!("fun f() {{\n    {body}\n    e()\n}}");
        is_misread(&source, first_error(&source))
    };
    for body in ["if (a) for (b in c) d()", "if (a) while (b) d()", "if (a) b() else for (b in c) d()", "if (a)\n        for (b in c) d()"] {
        assert!(told(body), "{body}");
    }
    for body in ["if (a) for (b in c) d(", "for (b in c d()", "if (a) forEach(b) d(", "val a = = 1"] {
        assert!(!told(body), "{body}");
    }
}
