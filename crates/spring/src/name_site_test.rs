use super::*;

fn parse(language_id: &str, source: &str) -> Tree {
    let mut parser = tree_sitter::Parser::new();
    let grammar = if language_id == JAVA { tree_sitter_java::LANGUAGE } else { crate::kotlin_grammar::LANGUAGE };
    parser.set_language(&grammar.into()).expect("a bundled grammar must load");
    parser.parse(source, None).expect("parse")
}

/// What a method with `body` tells of its last `Or`, `or` or `cr`.
fn site(language_id: &str, body: &str) -> Option<NameSite> {
    let source = match language_id {
        JAVA => format!("package shop;\n\nimport java.util.List;\n\nclass Shop {{\n    void run() {{\n        {body}\n    }}\n}}\n"),
        _ => format!("package shop\n\nimport shop.api.*\n\nclass Shop {{\n    fun run() {{\n        {body}\n    }}\n}}\n"),
    };
    let start = source.find(body).unwrap() + ["Or", "or", "cr"].iter().filter_map(|word| body.rfind(word)).max().unwrap();
    name_site(language_id, &parse(language_id, &source), &source, start)
}

fn types_only(language_id: &str, body: &str) -> Option<bool> {
    site(language_id, body).map(|site| site.types_only)
}

#[test]
fn a_java_name_fits_where_a_type_or_a_value_does() {
    for body in ["new Or", "List<Or", "final Or", "if (o instanceof Or", "@Or"] {
        assert_eq!(types_only(JAVA, body), Some(true), "{body}");
    }
    for body in ["Or", "return Or", "foo(Or", "x = (Or", "a > Or", "o -> Or", "@Bean\n        Or", "int x = 1;\n        Or", "\"a\" + Or"] {
        assert_eq!(types_only(JAVA, body), Some(false), "{body}");
    }
    // In the body of the class.
    assert_eq!(types_only(JAVA, "}\n    Or"), Some(true));
    for body in [
        "Order or", "List<Order> or", "Order[] or", "int or", "order.or", "Order::or", "// Or", "/* Or */", "\"Or\"", "class Or",
        "var or",
    ] {
        assert_eq!(types_only(JAVA, body), None, "{body}");
    }
}

#[test]
fn a_kotlin_name_fits_where_a_type_or_a_value_does() {
    for body in ["cr", "return cr", "val a = cr", "foo(cr", "a to cr", "1..cr", "a < cr", "x -> cr", "\"${cr}\"", "if (cr"] {
        assert_eq!(types_only(KOTLIN, body), Some(false), "{body}");
    }
    for body in ["val a: Or", "List<Or", "a is Or", "a as Or", "a as? Or", "fun Or", "@Or"] {
        assert_eq!(types_only(KOTLIN, body), Some(true), "{body}");
    }
    for body in ["val or", "class Or", "object Or", "order.or", "order?.or", "Order::or", "// Or", "\"Or\"", "fun f(or: Int) {}"] {
        assert_eq!(types_only(KOTLIN, body), None, "{body}");
    }
    assert_eq!(types_only(KOTLIN, "fun f(order: Or"), Some(true));
}

#[test]
fn a_file_knows_its_package_its_imports_and_its_own_types() {
    let java = site(JAVA, "Or").unwrap();
    assert_eq!(java.package, "shop");
    assert!(java.has("List") && java.has("Shop") && !java.has("Order"));
    for known in ["shop.Order", "java.util.List", "java.lang.String", "shop.Shop"] {
        assert!(java.knows(known), "{known}");
    }
    assert!(!java.knows("java.util.Map") && !java.knows("java.awt.List") && !java.knows("java.lang.reflect.Method"));

    let kotlin = site(KOTLIN, "Or").unwrap();
    assert!(kotlin.knows("shop.api.OrderDto") && kotlin.knows("kotlin.collections.List") && !kotlin.knows("java.util.List"));
}

#[test]
fn an_import_names_nothing_to_import() {
    for (language_id, source) in [(JAVA, "import java.util.List;\nimport Or"), (KOTLIN, "import Or"), (JAVA, "package Or"), (JAVA, "import Or;")] {
        let start = source.find("Or").unwrap();
        assert_eq!(name_site(language_id, &parse(language_id, source), source, start), None, "{source}");
    }
    assert_eq!(name_site("python", &parse(JAVA, "Or"), "Or", 0), None);
}
