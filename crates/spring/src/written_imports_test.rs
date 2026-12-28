use super::*;

/// Each import as `kind path`, with the file its `switch` makes.
fn told(language_id: &str, source: &str) -> Vec<(String, String)> {
    let mut parser = tree_sitter::Parser::new();
    let grammar = if language_id == JAVA { tree_sitter_java::LANGUAGE } else { crate::kotlin_grammar::LANGUAGE };
    parser.set_language(&grammar.into()).unwrap();
    let tree = parser.parse(source, None).unwrap();
    let imports = written_imports(language_id, &tree, source).into_iter();
    let told = imports.map(|import| {
        let whole = if import.is_whole { " whole" } else { "" };
        let switched = import.switch.and_then(|switch| fg_extension::apply_save_edits(source, &[switch])).unwrap_or_default();
        (format!("{:?} {}{whole}", import.kind, import.path), switched)
    });
    told.collect()
}

#[test]
fn a_java_import_says_whether_it_is_static_and_can_be_switched() {
    for (source, expected, switched) in [
        ("import java.util.List;", "Type java.util.List", "import static java.util.List;"),
        ("import static java.lang.Math.max;", "StaticMember java.lang.Math.max", "import java.lang.Math.max;"),
        ("import  static  java.lang.Math.*;", "StaticMember java.lang.Math whole", "import  java.lang.Math.*;"),
        ("import staticfiles.Order;", "Type staticfiles.Order", "import static staticfiles.Order;"),
    ] {
        assert_eq!(told(JAVA, source), [(expected.to_string(), switched.to_string())]);
    }
}

#[test]
fn a_kotlin_import_may_name_anything() {
    let source = "package shop\n\nimport shop.api.`in`.Order\nimport shop.data.*\nimport shop.toDto as dto\n";
    let told: Vec<String> = told(KOTLIN, source).into_iter().map(|(import, _)| import).collect();
    assert_eq!(told, ["Any shop.api.in.Order", "Any shop.data whole", "Any shop.toDto"]);
}

#[test]
fn an_import_that_is_not_finished_is_left_out() {
    assert_eq!(told(JAVA, "import java.util.;\nclass A {}\n"), []);
    assert_eq!(told(JAVA, "import java . util . List;\n"), []);
}
