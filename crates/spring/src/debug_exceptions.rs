//! The exceptions java-debug pauses on, and those it passes over. It can only be
//! told where they are thrown, by class name, and the same names count for the
//! caught ones and the others.

use fg_extension::{ExceptionChoice, ExceptionFilter, LocalizedText, ServerCommand};
use serde_json::json;

const CAUGHT: &str = "caught";
const UNCAUGHT: &str = "uncaught";

/// Spring Boot's developer tools leave the main thread by throwing one that
/// nothing catches, at every start.
const ALWAYS_PASSED_OVER: &[&str] = &["org.springframework.boot.devtools.*"];

/// Where exceptions are thrown by the hundred that say nothing of the project:
/// the JDK looking for classes, members and files, and the frameworks' own. A
/// small Spring Boot program throws 1,200 while it starts. What a project's code
/// gets thrown for a mistake of its own stays: `Integer`, `Optional`, the
/// collections, `java.time`, a failed assertion.
const PASSED_OVER_IF_CAUGHT: &[&str] = &[
    "java.lang.Class",
    "java.lang.ClassLoader",
    "java.lang.Enum",
    "java.lang.invoke.*",
    "java.lang.reflect.*",
    "java.io.*",
    "java.net.*",
    "java.nio.*",
    "java.security.*",
    "java.util.ResourceBundle*",
    "java.util.ServiceLoader*",
    "java.util.concurrent.*",
    "java.util.jar.*",
    "java.util.zip.*",
    "javax.*",
    "jdk.*",
    "sun.*",
    "com.sun.*",
    "jakarta.*",
    "kotlin.reflect.*",
    "kotlinx.*",
    "org.springframework.*",
    "org.apache.*",
    "org.hibernate.*",
    "org.aspectj.*",
    "org.gradle.*",
    "org.jetbrains.*",
    "org.junit.jupiter.engine.*",
    "org.junit.platform.*",
    "org.mockito.internal.*",
    "org.slf4j.*",
    "org.thymeleaf.*",
    "org.yaml.*",
    "org.flywaydb.*",
    "org.h2.*",
    "org.postgresql.*",
    "com.fasterxml.*",
    "com.mysql.*",
    "com.zaxxer.*",
    "ch.qos.logback.*",
    "io.micrometer.*",
    "io.netty.*",
    "liquibase.*",
    "net.bytebuddy.*",
    "reactor.*",
    "tools.jackson.*",
];

pub(crate) fn filters() -> Vec<ExceptionFilter> {
    let filter = |id: &str, pt: &str, en: &str, is_default| ExceptionFilter {
        id: id.to_string(),
        labels: vec![LocalizedText::new("pt-BR", pt), LocalizedText::new("en-US", en)],
        is_default,
    };
    vec![
        filter(UNCAUGHT, "Não capturadas", "Uncaught", true),
        filter(CAUGHT, "Capturadas (exceto as internas do JDK e dos frameworks)", "Caught (except the JDK's and the frameworks' own)", false),
    ]
}

/// Tells java-debug which exceptions to pause on, and which classes' to pass
/// over: none of the frameworks' once the exceptions are chosen by name, as
/// Spring itself throws its `DataIntegrityViolationException`. All its settings
/// go at once; those not named are its defaults, which are what it had.
pub(crate) fn settings(chosen: &ExceptionChoice) -> ServerCommand {
    // `exceptionFiltersUpdated` is what makes a session that runs follow.
    command(chosen, json!({ "exceptionFiltersUpdated": true }))
}

/// Has java-debug list `static` fields among the variables, or no longer.
pub(crate) fn static_settings(chosen: &ExceptionChoice, shown: bool) -> ServerCommand {
    command(chosen, json!({ "showStaticVariables": shown }))
}

fn command(chosen: &ExceptionChoice, mut settings: serde_json::Value) -> ServerCommand {
    let any_caught = chosen.classes.is_empty() && chosen.filters.iter().any(|filter| filter == CAUGHT);
    let passed_over = ALWAYS_PASSED_OVER.iter().chain(any_caught.then_some(PASSED_OVER_IF_CAUGHT).into_iter().flatten());
    settings["exceptionFilters"] = json!({
        "exceptionTypes": chosen.classes.iter().map(|class| binary_name(class)).collect::<Vec<_>>(),
        "skipClasses": passed_over.collect::<Vec<_>>(),
    });
    ServerCommand {
        command: "vscode.java.updateDebugSettings".to_string(),
        // The settings are a string that holds JSON.
        arguments: vec![json!(settings.to_string()).to_string()],
    }
}

/// What the JVM calls the class written `shop.Orders.Missing`:
/// `shop.Orders$Missing`. A package's name starts with a small letter.
fn binary_name(class: &str) -> String {
    let mut name = String::with_capacity(class.len());
    let mut is_in_class = false;
    for part in class.split('.') {
        if !name.is_empty() {
            name.push(if is_in_class { '$' } else { '.' });
        }
        name.push_str(part);
        is_in_class |= part.starts_with(char::is_uppercase);
    }
    name
}

#[cfg(test)]
#[path = "debug_exceptions_test.rs"]
mod debug_exceptions_test;
