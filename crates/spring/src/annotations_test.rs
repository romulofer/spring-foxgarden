use super::*;

#[test]
fn candidates_carry_their_own_import_path() {
    let candidates = candidates(JAVA);
    let component = candidates.iter().find(|c| c.name == "Component").unwrap();
    assert_eq!(component.qualified_name, "org.springframework.stereotype.Component");
}

#[test]
fn a_spring_annotation_is_named_as_its_import_says() {
    for annotation in SPRING_ANNOTATIONS {
        assert_eq!(annotation.name, simple_name(annotation.import_path));
    }
}

#[test]
fn java_is_offered_lomboks_annotations_with_their_own_package() {
    let candidates = candidates(JAVA);
    let lomboks = |name: &str| {
        let found = candidates.iter().find(|c| c.name == name && c.qualified_name.starts_with("lombok."));
        found.map(|c| c.qualified_name.as_str())
    };
    assert_eq!(lomboks("Data"), Some("lombok.Data"));
    assert_eq!(lomboks("NonNull"), Some("lombok.NonNull"));
    assert_eq!(lomboks("SuperBuilder"), Some("lombok.experimental.SuperBuilder"));
    assert_eq!(lomboks("Slf4j"), Some("lombok.extern.slf4j.Slf4j"));
    assert_eq!(lomboks("Log4j2"), Some("lombok.extern.log4j.Log4j2"));
}

#[test]
fn kotlin_is_offered_springs_annotations_only() {
    let (lomboks, springs): (Vec<_>, Vec<_>) =
        candidates(JAVA).into_iter().partition(|c| c.qualified_name.starts_with("lombok."));
    assert_eq!(lomboks.len(), lombok::ANNOTATIONS.len());
    assert_eq!(candidates(KOTLIN), springs);
}

#[test]
fn value_is_the_only_name_spring_and_lombok_share() {
    let shared: Vec<_> =
        lombok::ANNOTATIONS.iter().copied().filter(|path| spring_annotation(simple_name(path)).is_some()).collect();
    assert_eq!(shared, [lombok::VALUE]);
}

#[test]
fn how_a_value_annotation_is_written_tells_whose_it_is() {
    let meant_in = |source: &str| meant(JAVA, source, source.find('@').unwrap()).map(|c| c.qualified_name);
    let springs = spring_annotation("Value").map(str::to_string);
    let lomboks = Some(lombok::VALUE.to_string());
    assert_eq!(meant_in("class A { @Value(\"${port}\") int port; }"), springs);
    assert_eq!(meant_in("class A { @Value("), springs);
    assert_eq!(meant_in("@Value\nclass A {}"), lomboks);
    assert_eq!(meant_in("@Value final class A {}"), lomboks);
    assert_eq!(meant_in("@Value(staticConstructor = \"of\") class A {}"), lomboks);
    assert_eq!(meant_in("@Data class A {}"), None);
    assert_eq!(meant(KOTLIN, "@Value class A", 0), None);
}

#[test]
fn other_languages_get_none() {
    assert!(candidates("yaml").is_empty());
}
