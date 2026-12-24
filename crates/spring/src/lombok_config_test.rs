use super::*;

fn of(configs: &LombokConfigs, source: &str) -> LombokConfig {
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&tree_sitter_java::LANGUAGE.into()).unwrap();
    let tree = parser.parse(source, None).unwrap();
    (*configs.of_source(tree.root_node(), source)).clone()
}

#[test]
fn a_folders_file_counts_for_it_and_those_below() {
    let dir = tempfile::tempdir().unwrap();
    let write = |folder: &str, name: &str, text: &str| {
        std::fs::create_dir_all(dir.path().join(folder)).unwrap();
        std::fs::write(dir.path().join(folder).join(name), text).unwrap();
    };
    assert_eq!(of(&LombokConfigs::of_project(dir.path()), "class A {}"), LombokConfig::default());

    write("", FILE_NAME, "lombok.log.fieldName = logger # ours\nLOMBOK.accessors.chain=TRUE\n");
    write("target/classes", FILE_NAME, "lombok.builder.className = Never\n");
    write(".hidden", FILE_NAME, "lombok.builder.className = Never\n");
    write("web/src/main/java/shop", "Page.java", "package shop;\nclass Page {}\nclass Side {}\n");
    let of_project = LombokConfig { is_chained: Some(true), logger: Some("logger".to_string()), ..LombokConfig::default() };
    let configs = LombokConfigs::of_project(dir.path());
    assert!(configs.of_types.is_empty(), "one counts for all");
    assert_eq!(of(&configs, "package shop;\nclass Page {}"), of_project);

    write("app", FILE_NAME, "clear lombok.log.fieldName\nlombok.accessors.fluent = true\n");
    write("app/src/main/java/shop", "Order.java", "package shop;\n@Data public class Order {}\n");
    write("app/src/main/java/shop/api", "Dto.java", "package shop.api;\nclass Dto {}\n");
    write("alone", FILE_NAME, "config.stopBubbling = true\n");
    write("alone", "Main.java", "class Main {}\n");
    let of_app = LombokConfig { is_fluent: Some(true), logger: None, ..of_project.clone() };
    let configs = LombokConfigs::of_project(dir.path());
    for (source, expected) in [
        ("package shop;\nimport lombok.*;\n@Data public class Order {}", &of_app),
        ("package shop;\nclass Side {}", &of_project),
        ("package shop.api;\nclass New {}", &of_app),
        // Two folders have one.
        ("package shop;\nclass New {}", &of_project),
        ("package other;\nclass New {}", &of_project),
        ("class Main {}", &LombokConfig { is_alone: true, ..LombokConfig::default() }),
        ("", &LombokConfig { is_alone: true, ..LombokConfig::default() }),
    ] {
        assert_eq!(of(&configs, source), *expected, "{source}");
    }
}

#[test]
fn a_list_grows_and_shrinks_and_a_setting_is_cleared() {
    let mut config = LombokConfig::default();
    config.add("lombok.accessors.prefix += m_\nlombok.accessors.prefix += f\nlombok.accessors.prefix -= m_\nlombok.accessors.fluent = true\nclear lombok.accessors.fluent\nnonsense\n = \n");
    assert_eq!(config, LombokConfig { prefixes: Some(vec!["f".to_string()]), ..LombokConfig::default() });
}
