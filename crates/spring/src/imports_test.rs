use super::*;

fn parse(language: tree_sitter::Language, source: &str) -> Tree {
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&language).expect("a bundled grammar must load");
    parser.parse(source, None).expect("parse")
}

fn parsed(language_id: &str, source: &str) -> Tree {
    match language_id {
        JAVA => parse(tree_sitter_java::LANGUAGE.into(), source),
        _ => parse(crate::kotlin_grammar::LANGUAGE.into(), source),
    }
}

/// The edit as the `(byte, text)` pair the assertions below read.
fn edit(tree: &Tree, source: &str, language_id: &str, qualified_name: &str) -> (usize, String) {
    let edit = import_edit(tree, source, language_id, qualified_name).expect("an edit");
    (edit.byte, edit.text)
}

#[test]
fn a_language_that_is_not_jvm_gets_no_edit() {
    let source = "class Foo {}\n";
    let tree = parsed(JAVA, source);
    assert!(import_edit(&tree, source, "yaml", "a.B").is_none());
}

#[test]
fn java_existing_imports_strips_the_terminator_and_reports_document_order() {
    let source = "package com.example;\n\nimport java.util.List;\nimport java.util.Map;\n\nclass Foo {}\n";
    let tree = parsed(JAVA, source);
    let imports = existing_imports(tree.root_node(), source, JAVA);
    assert_eq!(
        imports.iter().map(|i| i.path.as_str()).collect::<Vec<_>>(),
        vec!["java.util.List", "java.util.Map"]
    );
    assert_eq!(&source[imports[0].byte_range.clone()], "import java.util.List;");
}

#[test]
fn java_static_import_has_the_static_keyword_stripped_from_its_own_path() {
    let source = "import static org.junit.Assert.assertEquals;\n\nclass Foo {}\n";
    let tree = parsed(JAVA, source);
    let imports = existing_imports(tree.root_node(), source, JAVA);
    assert_eq!(imports[0].path, "org.junit.Assert.assertEquals");
}

#[test]
fn kotlin_existing_imports_has_no_terminator_to_strip() {
    let source = "package com.example\n\nimport java.util.List\n\nclass Foo\n";
    let tree = parsed(KOTLIN, source);
    let imports = existing_imports(tree.root_node(), source, KOTLIN);
    assert_eq!(imports[0].path, "java.util.List");
}

#[test]
fn a_language_with_no_import_vocabulary_reports_none() {
    let source = "key: value\n";
    let tree = parsed(JAVA, source);
    assert!(existing_imports(tree.root_node(), source, "yaml").is_empty());
}

#[test]
fn import_insertion_finds_the_alphabetically_correct_before_slot() {
    let existing = vec![
        ExistingImport {
            path: "java.util.List".to_string(),
            is_static: false,
            byte_range: 0..10,
        },
        ExistingImport {
            path: "java.util.Set".to_string(),
            is_static: false,
            byte_range: 20..30,
        },
    ];
    assert_eq!(
        import_insertion(&existing, "java.util.Map"),
        ImportInsertion::Before(20)
    );
}

#[test]
fn import_insertion_falls_back_to_after_the_last_import_when_new_path_sorts_last() {
    let existing = vec![
        ExistingImport {
            path: "java.util.List".to_string(),
            is_static: false,
            byte_range: 0..10,
        },
        ExistingImport {
            path: "java.util.Map".to_string(),
            is_static: false,
            byte_range: 20..30,
        },
    ];
    assert_eq!(
        import_insertion(&existing, "org.springframework.stereotype.Component"),
        ImportInsertion::AfterLast(30)
    );
}

#[test]
fn import_insertion_reports_already_imported_for_an_exact_match() {
    let existing = vec![ExistingImport {
        path: "org.springframework.stereotype.Component".to_string(),
        is_static: false,
        byte_range: 0..10,
    }];
    assert_eq!(
        import_insertion(&existing, "org.springframework.stereotype.Component"),
        ImportInsertion::AlreadyImported
    );
}

#[test]
fn import_insertion_with_no_existing_imports_reports_after_last_zero() {
    assert_eq!(
        import_insertion(&[], "org.springframework.stereotype.Component"),
        ImportInsertion::AfterLast(0)
    );
}

/// A package that only starts with the letters of `static` keeps them.
#[test]
fn a_package_starting_with_static_is_not_mistaken_for_the_modifier() {
    let source = "import staticfiles.Config;\n\nclass Foo {}\n";
    let tree = parsed(JAVA, source);
    assert_eq!(existing_imports(tree.root_node(), source, JAVA)[0].path, "staticfiles.Config");

    let source = "import statistics.Mean\n\nclass Foo\n";
    let tree = parsed(KOTLIN, source);
    assert_eq!(existing_imports(tree.root_node(), source, KOTLIN)[0].path, "statistics.Mean");
}

#[test]
fn already_imported_yields_no_edit() {
    let source = "import org.springframework.stereotype.Component;\n\nclass Foo {}\n";
    let tree = parsed(JAVA, source);
    assert!(import_edit(&tree, source, JAVA, "org.springframework.stereotype.Component").is_none());
}

#[test]
fn java_with_no_imports_at_all_inserts_after_the_package_declaration() {
    let source = "package com.example;\n\nclass Foo {}\n";
    let tree = parsed(JAVA, source);
    let (byte, insertion) = edit(&tree, source, JAVA, "org.springframework.stereotype.Component");
    assert_eq!(byte, "package com.example;".len());
    assert_eq!(insertion, "\n\nimport org.springframework.stereotype.Component;");

    let mut result = source.to_string();
    result.insert_str(byte, &insertion);
    assert_eq!(
        result,
        "package com.example;\n\nimport org.springframework.stereotype.Component;\n\nclass Foo {}\n"
    );
}

#[test]
fn java_with_no_package_and_no_imports_inserts_at_the_very_start() {
    let source = "class Foo {}\n";
    let tree = parsed(JAVA, source);
    let (byte, insertion) = edit(&tree, source, JAVA, "org.springframework.stereotype.Component");
    assert_eq!(byte, 0);
    assert_eq!(insertion, "import org.springframework.stereotype.Component;\n\n");
}

#[test]
fn java_inserts_at_the_correct_alphabetical_slot_among_existing_imports() {
    // "org.springframework.stereotype.Component" sorts after
    // "java.util.List" (`j` < `o`) but before "org.springframework.
    // web.bind.annotation.RestController" (`stereotype` < `web`) —
    // genuinely bracketing the insertion point, unlike two plain
    // `java.util.*` imports (which both sort *before* any
    // `org.springframework.*` one).
    let source =
        "import java.util.List;\nimport org.springframework.web.bind.annotation.RestController;\n\nclass Foo {}\n";
    let tree = parsed(JAVA, source);
    let (byte, insertion) = edit(&tree, source, JAVA, "org.springframework.stereotype.Component");

    let mut result = source.to_string();
    result.insert_str(byte, &insertion);
    assert_eq!(
        result,
        "import java.util.List;\nimport org.springframework.stereotype.Component;\nimport org.springframework.web.bind.annotation.RestController;\n\nclass Foo {}\n"
    );
}

#[test]
fn java_appends_after_the_last_import_when_the_new_one_sorts_last() {
    let source = "import java.util.List;\nimport java.util.Map;\n\nclass Foo {}\n";
    let tree = parsed(JAVA, source);
    let (byte, insertion) = edit(&tree, source, JAVA, "org.springframework.beans.factory.annotation.Value");

    let mut result = source.to_string();
    result.insert_str(byte, &insertion);
    assert_eq!(
        result,
        "import java.util.List;\nimport java.util.Map;\nimport org.springframework.beans.factory.annotation.Value;\n\nclass Foo {}\n"
    );
}

#[test]
fn kotlin_import_has_no_semicolon() {
    let source = "package com.example\n\nclass Foo\n";
    let tree = parsed(KOTLIN, source);
    let (_byte, insertion) = edit(&tree, source, KOTLIN, "org.springframework.stereotype.Component");
    assert_eq!(insertion, "\n\nimport org.springframework.stereotype.Component");
}

/// `source` with `qualified_name` imported.
fn imported(source: &str, language_id: &str, qualified_name: &str) -> String {
    let (byte, text) = edit(&parsed(language_id, source), source, language_id, qualified_name);
    let mut out = source.to_string();
    out.insert_str(byte, &text);
    out
}

#[test]
fn a_classs_method_is_imported_static_in_java_alone() {
    let name = "org.assertj.core.api.Assertions.assertThat";
    assert_eq!(imported("package a;\n\nclass T {}\n", JAVA, name), format!("package a;\n\nimport static {name};\n\nclass T {{}}\n"));
    assert_eq!(imported("package a\n\nclass T\n", KOTLIN, name), format!("package a\n\nimport {name}\n\nclass T\n"));
    let source = format!("import static {name};\n\nclass T {{}}\n");
    assert!(import_edit(&parsed(JAVA, &source), &source, JAVA, name).is_none());
}

#[test]
fn static_imports_and_the_others_keep_to_their_own_blocks() {
    let types = "import b.B;\nimport z.Z;\n";
    let statics = "import static m.M.a;\nimport static m.M.z;\n";
    let class = "\nclass T {}\n";
    let method = "m.M.m";
    assert_eq!(imported(&format!("{types}{class}"), JAVA, method), format!("{types}\nimport static m.M.m;\n{class}"));
    let sorted = "import static m.M.a;\nimport static m.M.m;\nimport static m.M.z;\n";
    assert_eq!(imported(&format!("{types}\n{statics}{class}"), JAVA, method), format!("{types}\n{sorted}{class}"));
    // Not before the static import that sorts after it.
    let with_a = "import a.A;\nimport b.B;\nimport z.Z;\n";
    assert_eq!(imported(&format!("{statics}\n{types}{class}"), JAVA, "a.A"), format!("{statics}\n{with_a}{class}"));
    assert_eq!(imported(&format!("{statics}{class}"), JAVA, "a.A"), format!("{statics}\nimport a.A;\n{class}"));
}

#[test]
fn a_wildcard_covers_its_own_package_only() {
    let name = "org.springframework.stereotype.Component";
    for (language_id, end) in [(JAVA, ";"), (KOTLIN, "")] {
        let own = format!("import org.springframework.stereotype.*{end}\n\nclass T {{}}\n");
        assert!(import_edit(&parsed(language_id, &own), &own, language_id, name).is_none());
        let parent = format!("import org.springframework.*{end}\n\nclass T {{}}\n");
        assert!(import_edit(&parsed(language_id, &parent), &parent, language_id, name).is_some());
    }
    let methods = "import static m.M.*;\n\nclass T {}\n";
    assert!(import_edit(&parsed(JAVA, methods), methods, JAVA, "m.M.m").is_none());
}

/// Two types of one name cannot both be imported; two methods can.
#[test]
fn a_type_is_not_imported_over_another_of_its_name() {
    let source = "import lombok.Value;\n\nclass T {}\n";
    let spring = "org.springframework.beans.factory.annotation.Value";
    assert!(import_edit(&parsed(JAVA, source), source, JAVA, spring).is_none());
    let aliased = "import lombok.Value as LombokValue\n\nclass T\n";
    assert!(import_edit(&parsed(KOTLIN, aliased), aliased, KOTLIN, spring).is_some());
    let method = "import static a.A.get;\n\nclass T {}\n";
    assert!(import_edit(&parsed(JAVA, method), method, JAVA, "b.B.get").is_some());
}

#[test]
fn a_name_of_the_files_own_package_needs_no_import() {
    for (language_id, source) in [(KOTLIN, "package com.example.shop\n\nclass A\n"), (JAVA, "package com.example.shop;\n\nclass A {}\n")] {
        let tree = parsed(language_id, source);
        assert_eq!(import_edit(&tree, source, language_id, "com.example.shop.Order"), None);
        assert!(import_edit(&tree, source, language_id, "com.example.shop.data.Order").is_some());
        assert!(import_edit(&tree, source, language_id, "com.example.Order").is_some());
    }
}

#[test]
fn what_every_file_knows_is_not_imported() {
    for (source, language_id, name) in [
        ("package shop;\n", JAVA, "java.lang.String"),
        ("package shop\n", KOTLIN, "kotlin.collections.List"),
        ("package shop\n", KOTLIN, "kotlin.text.Regex"),
    ] {
        assert_eq!(import_edit(&parsed(language_id, source), source, language_id, name), None, "{name}");
    }
    let source = "package shop;\n";
    assert!(import_edit(&parsed(JAVA, source), source, JAVA, "java.lang.reflect.Method").is_some());
}

#[test]
fn a_type_in_no_package_needs_no_import() {
    for (language_id, source) in [(JAVA, "class Foo {}\n"), (JAVA, "package shop;\nclass Foo {}\n"), (KOTLIN, "class Foo\n")] {
        assert_eq!(import_edit(&parsed(language_id, source), source, language_id, "Base"), None, "{source}");
    }
    let source = "package shop\n\nclass Foo\n";
    assert!(import_edit(&parsed(KOTLIN, source), source, KOTLIN, "toDto").is_some());
}
