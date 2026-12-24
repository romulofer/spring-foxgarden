use super::*;

fn parse(language: tree_sitter::Language, source: &str) -> Tree {
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&language).expect("a bundled grammar must load");
    parser.parse(source, None).expect("parse")
}

/// `A(int a, String b)` for each.
fn written(language_id: &str, tree: &Tree, source: &str, type_name: &str) -> Vec<String> {
    let parameters = |method: &MethodSignature| {
        method.params.iter().map(|(type_, name)| format!("{type_} {name}")).collect::<Vec<_>>().join(", ")
    };
    let all = constructors(language_id, tree, source, type_name);
    all.iter().map(|constructor| format!("{}({})", constructor.name, parameters(constructor))).collect()
}

fn java(type_name: &str, source: &str) -> Vec<String> {
    written(JAVA, &parse(tree_sitter_java::LANGUAGE.into(), source), source, type_name)
}

fn kotlin(type_name: &str, source: &str) -> Vec<String> {
    written(KOTLIN, &parse(tree_sitter_kotlin_ng::LANGUAGE.into(), source), source, type_name)
}

const NONE: [&str; 0] = [];

#[test]
fn a_java_type_has_those_it_declares_or_one_without_parameters() {
    let code = "class Out { static class A { private A(int a) { } A(String b, Object... c) { } void run() { } } static class B { } }";
    assert_eq!(java("Out.A", code), ["A(String b, Object... c)", "A(int a)"]);
    assert_eq!(java("B", code), ["B()"]);
    assert_eq!(java("A", "enum A { X(1); A(int a) { } }"), ["A(int a)"]);
    assert_eq!(java("A", "interface A { }"), NONE);
    assert_eq!(java("Other", code), NONE);
}

#[test]
fn a_record_has_one_of_its_components() {
    assert_eq!(java("A", "record A(int a, String b) { A { check(a); } }"), ["A(int a, String b)"]);
    assert_eq!(java("A", "record A(int a) { A(int a) { this.a = a; } A(String b) { this(1); } }"), ["A(int a)", "A(String b)"]);
}

/// What is expected here is what Lombok 1.18.48 itself was seen to compile.
#[test]
fn lombok_adds_constructors() {
    let lombok = |code: &str| java("A", &format!("import lombok.*;\n{code}\n"));
    assert_eq!(lombok("@Data class A { final int a; int b; @NonNull String c; final int z = 1; }"), ["A(int a, String c)"]);
    assert_eq!(lombok("@Data class A { final int a; A(String x) { a = 1; } }"), ["A(String x)"]);
    assert_eq!(lombok("@Value class A { int a; int b = 2; String c; }"), ["A(int a, String c)"]);
    assert_eq!(lombok("@Data @Builder class A { int a; final String b; }"), ["A(int a, String b)"]);
    assert_eq!(lombok("@AllArgsConstructor @NoArgsConstructor class A { int a; static int s; int $x; final int i = 3; }"), ["A(int a)", "A()"]);
    assert_eq!(lombok("@RequiredArgsConstructor class A { int a; final int b; A() { b = 1; } }"), ["A()", "A(int b)"]);
    assert_eq!(lombok("@AllArgsConstructor(access = AccessLevel.NONE) class A { int a; }"), ["A()"]);
    assert_eq!(lombok("@Getter class A { int a; }"), ["A()"]);
    assert_eq!(lombok("@AllArgsConstructor enum A { X(1); final int a; }"), ["A(int a)"]);
    // Only the type itself can call these.
    assert_eq!(lombok("@AllArgsConstructor(staticName = \"of\") class A { int a; }"), NONE);
    assert_eq!(lombok("@Data(staticConstructor = \"of\") class A { final int a; }"), NONE);
    let experimental = |code: &str| java("A", &format!("import lombok.NoArgsConstructor;\nimport lombok.experimental.*;\n{code}\n"));
    assert_eq!(experimental("@UtilityClass class A { int a; }"), NONE);
    assert_eq!(experimental("@SuperBuilder class A { int a; }"), NONE);
    assert_eq!(experimental("@SuperBuilder @NoArgsConstructor class A { int a; }"), ["A()"]);
}

#[test]
fn a_kotlin_class_has_a_primary_one_and_others() {
    let code = "class A(val a: Int = 1, vararg names: String, private val b: List<Int>) {\n    constructor(c: String, vararg d: Int) : this(1)\n    private constructor() : this(2)\n    class B\n}\n";
    assert_eq!(kotlin("A", code), ["A(Int a, String... names, List<Int> b)", "A(String c, Int... d)", "A()"]);
    assert_eq!(kotlin("A.B", code), ["B()"]);
    assert_eq!(kotlin("A", "class A { constructor(c: String) }"), ["A(String c)"]);
    assert_eq!(kotlin("A", "enum class A(val a: Int) { X(1) }"), ["A(Int a)"]);
    assert_eq!(kotlin("A", "interface A"), NONE);
    assert_eq!(kotlin("A", "object A"), NONE);
}
