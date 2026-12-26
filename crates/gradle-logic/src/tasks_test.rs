use super::*;

fn names(script: &str) -> Vec<String> {
    declared_tasks(script).into_iter().map(|(line, name)| format!("{line} {name}")).collect()
}

#[test]
fn a_task_is_found_however_it_is_declared() {
    let script = "\
tasks.register(\"a\") { doLast { println(\"x\") } }
tasks.register<Copy>(\"b\") {
}
val c by tasks.registering
val d by tasks.creating(Copy::class)
tasks {
    register<Test>(\"e\")
    val f by registering { }
}
task(\"g\")
tasks.create(\"h\", Copy::class)
";
    assert_eq!(names(script), ["0 a", "1 b", "3 c", "4 d", "6 e", "7 f", "9 g", "10 h"]);
}

#[test]
fn groovys_tasks_are_found_too() {
    assert_eq!(names("task a {\n}\ntask b(type: Copy) {\n}\ntasks.register('c', Copy) {\n}\n"), ["0 a", "2 b", "4 c"]);
}

#[test]
fn a_task_of_other_modules_or_one_that_is_only_configured_is_none() {
    let script = "\
subprojects { tasks.register(\"a\") }
tasks.named(\"b\") { }
tasks.withType<Test> { useJUnitPlatform() }
tasks.register(\"gen$name\")
configurations.create(\"c\")
gradlePlugin { plugins { register(\"d\") { } } }
";
    assert_eq!(names(script), [""; 0]);
}
