use super::*;

/// What is told of the `|` in `source`.
fn site(language_id: &str, source: &str) -> Option<ImportSite> {
    let byte = source.find('|').expect("a caret");
    let source = source.replace('|', "");
    let mut parser = tree_sitter::Parser::new();
    let grammar = if language_id == JAVA { tree_sitter_java::LANGUAGE } else { crate::kotlin_grammar::LANGUAGE };
    parser.set_language(&grammar.into()).expect("a bundled grammar must load");
    import_site(language_id, &parser.parse(&source, None).expect("parse"), &source, byte)
}

fn within(language_id: &str, source: &str) -> Option<String> {
    site(language_id, source).map(|site| site.within)
}

#[test]
fn what_comes_before_the_name_at_the_caret_is_told() {
    for (written, expected) in [("import |", ""), ("import ja|", ""), ("import java.|", "java"), ("import java.util.|", "java.util"), ("import java.util.Li|", "java.util"), ("import java.util.Map.|", "java.util.Map")] {
        for language_id in [JAVA, KOTLIN] {
            let source = format!("package shop\n\n{written}\n\nclass Shop {{\n}}\n");
            assert_eq!(within(language_id, &source).as_deref(), Some(expected), "{written}");
        }
    }
    let source = "import java.util.Li|";
    assert_eq!(site(JAVA, source).unwrap().start, source.find("Li").unwrap());
    assert_eq!(within(KOTLIN, "import shop.`in`.Or|").as_deref(), Some("shop.in"));
}

#[test]
fn a_static_import_goes_on_into_a_type() {
    let site_of = |source: &str| site(JAVA, source).map(|site| (site.within, site.of_members));
    assert_eq!(site_of("import static java.util.Map.|"), Some(("java.util.Map".to_string(), true)));
    assert_eq!(site_of("import staticfiles.|"), Some(("staticfiles".to_string(), false)));
    assert_eq!(site_of("import static|"), Some((String::new(), false)));
}

#[test]
fn only_java_ends_an_import_and_only_once() {
    assert_eq!(site(JAVA, "import java.util.Li|\nclass A {}").unwrap().ending, ";");
    for source in ["import java.util.Li|;", "import java.ut|.List;", "import java.util.Li|st;"] {
        assert_eq!(site(JAVA, source).unwrap().ending, "", "{source}");
    }
    assert_eq!(site(KOTLIN, "import java.util.Li|\nclass A").unwrap().ending, "");
}

#[test]
fn anywhere_else_nothing_is_imported() {
    for source in ["// import java.|", "/*\nimport java.|\n*/", "important.|", "import java.util.List; x.|", "class A { String a = \"\"\"\n    import java.|\n    \"\"\"; }", "package java.|", "import .|", "import java..|"] {
        assert_eq!(site(JAVA, source), None, "{source}");
    }
    assert_eq!(site(KOTLIN, "import shop.Order as Or|"), None, "a name of the file's own");
}
