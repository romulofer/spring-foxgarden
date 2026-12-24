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
