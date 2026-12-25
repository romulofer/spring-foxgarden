use super::*;

/// The classes java-debug is told to pass over.
fn passed_over(filters: &[&str]) -> Vec<String> {
    let filters: Vec<String> = filters.iter().map(|filter| filter.to_string()).collect();
    let told = settings(&filters);
    assert_eq!((told.command.as_str(), told.arguments.len()), ("vscode.java.updateDebugSettings", 1));
    let text: String = serde_json::from_str(&told.arguments[0]).expect("a string");
    let settings: serde_json::Value = serde_json::from_str(&text).expect("that holds JSON");
    assert_eq!(settings["exceptionFiltersUpdated"], true);
    serde_json::from_value(settings["exceptionFilters"]["skipClasses"].clone()).unwrap()
}

#[test]
fn only_caught_exceptions_are_passed_over_by_where_the_frameworks_throw_them() {
    assert_eq!(passed_over(&["uncaught"]), ["org.springframework.boot.devtools.*"]);
    let caught = passed_over(&["uncaught", "caught"]);
    assert!(caught.iter().any(|class| class == "java.lang.ClassLoader"));
    // JDWP takes a `*` at one end of a name, no other pattern.
    assert!(caught.iter().all(|class| !class[..class.len() - 1].contains('*')), "{caught:?}");
    let passes_over = |thrown_in: &str| caught.iter().any(|class| class.strip_suffix('*').map_or(class == thrown_in, |start| thrown_in.starts_with(start)));
    for kept in ["java.lang.Integer", "java.util.Optional", "java.util.ArrayList", "java.util.Objects", "org.junit.jupiter.api.AssertionUtils", "com.example.Main"] {
        assert!(!passes_over(kept), "{kept}");
    }
    assert!(passes_over("org.springframework.util.ClassUtils"));
}

#[test]
fn only_the_uncaught_ones_are_chosen_at_first() {
    let chosen: Vec<String> = filters().into_iter().filter(|filter| filter.is_default).map(|filter| filter.id).collect();
    assert_eq!(chosen, ["uncaught"]);
}
