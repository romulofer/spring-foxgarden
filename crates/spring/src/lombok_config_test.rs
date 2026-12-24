use super::*;

#[test]
fn the_nearest_file_to_the_projects_folder_counts() {
    let dir = tempfile::tempdir().unwrap();
    let write = |folder: &str, text: &str| {
        std::fs::create_dir_all(dir.path().join(folder)).unwrap();
        std::fs::write(dir.path().join(folder).join(FILE_NAME), text).unwrap();
    };
    assert_eq!(LombokConfig::of_project(dir.path()), LombokConfig::default());

    write("", "config.stopBubbling = true\nlombok.log.fieldName = logger # ours\nLOMBOK.accessors.chain=TRUE\n");
    write("app/web", "lombok.log.fieldName = other\nlombok.accessors.fluent = true\n");
    write("target/classes", "lombok.builder.className = Never\n");
    write(".hidden", "lombok.builder.className = Never\n");
    let expected = LombokConfig { is_fluent: Some(true), is_chained: Some(true), logger: Some("logger".to_string()), ..LombokConfig::default() };
    assert_eq!(LombokConfig::of_project(dir.path()), expected);
}

#[test]
fn a_list_grows_and_shrinks_and_a_setting_is_cleared() {
    let mut config = LombokConfig::default();
    config.add("lombok.accessors.prefix += m_\nlombok.accessors.prefix += f\nlombok.accessors.prefix -= m_\nlombok.accessors.fluent = true\nclear lombok.accessors.fluent\nnonsense\n = \n");
    assert_eq!(config, LombokConfig { prefixes: Some(vec!["f".to_string()]), ..LombokConfig::default() });
}
