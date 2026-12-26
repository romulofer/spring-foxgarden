use super::*;

const CATALOG: &str = "\
[versions]
lombok = \"1.18.48\"

[libraries]
lombok = { module = \"org.projectlombok:lombok\", version.ref = \"lombok\" }
boot-web = { group = \"org.springframework.boot\", name = \"spring-boot-starter-web\" } # the web
assertj_core = \"org.assertj:assertj-core:3.26.0\"

[bundles]
tests = [
    \"assertj_core\",
]

[plugins]
boot = { id = \"org.springframework.boot\", version = \"4.0.0\" }
";

fn catalog() -> Catalog {
    Catalog::read(Path::new("libs.versions.toml"), CATALOG)
}

#[test]
fn a_library_is_known_however_it_is_written() {
    let accessor = |module: &str| catalog().accessor(module);
    assert_eq!(accessor("org.projectlombok:lombok").unwrap(), "libs.lombok");
    assert_eq!(accessor("org.springframework.boot:spring-boot-starter-web").unwrap(), "libs.boot.web");
    assert_eq!(accessor("org.assertj:assertj-core").unwrap(), "libs.assertj.core");
    assert_eq!(accessor("org.springframework.boot"), None);
}

#[test]
fn a_library_is_used_by_its_accessor_or_in_a_bundle() {
    let is_used = |code: &str, artifact: &str| catalog().is_used(code, artifact);
    assert!(is_used("implementation(libs.boot.web)", "spring-boot-starter-web"));
    assert!(is_used("compileOnly(libs.lombok.get())", "lombok"));
    assert!(is_used("testImplementation(libs.bundles.tests)", "assertj-core"));
    assert!(!is_used("implementation(libs.boot.web.test)", "spring-boot-starter-web"));
    assert!(!is_used("implementation(mylibs.lombok)", "lombok"));
}

#[test]
fn a_library_is_added_after_the_last_one() {
    let added = add_library(CATALOG, "org.mockito:mockito-core", "mockito-core", Some("5.0.0")).unwrap();
    let line = "assertj_core = \"org.assertj:assertj-core:3.26.0\"\nmockito-core = { module = \"org.mockito:mockito-core\", version = \"5.0.0\" }\n\n[bundles]";
    assert!(added.contains(line), "{added}");
    assert_eq!(new_accessor("mockito-core"), "libs.mockito.core");
    assert_eq!(add_library(&added, "org.mockito:mockito-core", "mockito-core", None), None);
}

#[test]
fn a_catalog_without_libraries_gets_the_section() {
    let expected = "[versions]\na = \"1\"\n\n[libraries]\nlombok = { module = \"org.projectlombok:lombok\" }\n";
    assert_eq!(add_library("[versions]\na = \"1\"", "org.projectlombok:lombok", "lombok", None).unwrap(), expected);
}
