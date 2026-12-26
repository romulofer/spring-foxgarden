use super::*;

#[test]
fn a_type_that_the_last_build_made_is_found() {
    let dir = tempfile::tempdir().unwrap();
    let made = [
        "maven/target/generated-sources/annotations/com/example/OrderMapperImpl.java",
        "gradle/build/generated/sources/annotationProcessor/java/main/com/example/QOrder.java",
        "gradle/build/generated/ksp/main/kotlin/com/example/OrderJson.kt",
        "gradle/build/classes/java/main/com/example/Compiled.class",
    ];
    for path in made {
        let path = dir.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "").unwrap();
    }
    let is_made = |module: &str, name: &str| is_made_by_the_build(&dir.path().join(module).join("src/main/java/com/example/src/App.java"), name);
    assert!(is_made("maven", "com.example.OrderMapperImpl"));
    for name in ["com.example.QOrder", "com.example.OrderJson", "com.example.Compiled"] {
        assert!(is_made("gradle", name), "{name}");
    }
    assert!(!is_made("maven", "com.example.QOrder"), "another module's");
    assert!(!is_made("gradle", "org.example.QOrder"));
    assert!(!is_made_by_the_build(Path::new("/App.java"), "App"));
}
