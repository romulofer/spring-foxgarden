use super::*;

fn unchecked(source: &str, name: &str) -> bool {
    let mut parser = tree_sitter::Parser::new();
    parser
        .set_language(&tree_sitter_java::LANGUAGE.into())
        .expect("a bundled grammar must load");
    let tree = parser.parse(source, None).expect("parse");
    is_unchecked_exception(&tree, source, name)
}

#[test]
fn java_lang_needs_no_import() {
    assert!(unchecked("class A {}", "IllegalStateException"));
    assert!(unchecked("class A {}", "java.lang.IllegalStateException"));
    assert!(!unchecked("class A {}", "InterruptedException"));
    assert!(!unchecked("class A {}", "Exception"));
}

#[test]
fn another_package_is_told_by_its_import() {
    let name = "DataAccessException";
    assert!(unchecked("import org.springframework.dao.DataAccessException;\nclass A {}", name));
    assert!(unchecked("import org.springframework.dao.*;\nclass A {}", name));
    assert!(unchecked("class A {}", "org.springframework.dao.DataAccessException"));
    assert!(!unchecked("class A {}", name), "no import says which one it is");
    assert!(!unchecked("import demo.DataAccessException;\nclass A {}", name));
}

#[test]
fn an_import_of_the_same_name_hides_java_lang() {
    assert!(!unchecked("import demo.SecurityException;\nclass A {}", "SecurityException"));
}

#[test]
fn a_class_of_the_file_is_followed_to_what_it_extends() {
    let source = "class A {\n    static class Gone extends NotFound {}\n    static class NotFound extends RuntimeException {}\n    static class Late extends Exception {}\n}\n";
    assert!(unchecked(source, "Gone"));
    assert!(unchecked(source, "NotFound"));
    assert!(!unchecked(source, "Late"));
}

#[test]
fn a_class_of_the_file_hides_a_known_name() {
    assert!(!unchecked("class SecurityException extends Exception {}", "SecurityException"));
    assert!(!unchecked("class SecurityException {}", "SecurityException"));
}

#[test]
fn classes_extending_each_other_do_not_loop() {
    assert!(!unchecked("class A extends B {}\nclass B extends A {}\n", "A"));
    assert!(!unchecked("class Error extends Error {}\n", "Error"));
}
