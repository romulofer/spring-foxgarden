use super::*;

/// Each call as `line name(argument) in block.block`.
fn told(script: &str) -> Vec<String> {
    calls(script)
        .into_iter()
        .map(|call| {
            let argument = call.argument.map(|argument| format!("({argument})")).unwrap_or_default();
            let property = call.property.map(|property| format!("{property}=")).unwrap_or_default();
            format!("{} {property}{}{argument} in {}", call.line, call.name, call.within.join("/"))
        })
        .collect()
}

#[test]
fn a_call_knows_its_line_its_first_argument_and_the_blocks_around_it() {
    let script = "kotlin {\n    jvm(\"desktop\") {\n        withJava()\n    }\n    js(IR) { browser() }\n}\n";
    assert_eq!(
        told(script),
        ["0 kotlin in ", "1 jvm(desktop) in kotlin", "2 withJava in kotlin/jvm", "4 js in kotlin", "4 browser in kotlin/js"]
    );
}

#[test]
fn comments_and_strings_are_no_calls() {
    let script = "// jvm()\n/* js()\n */\nval a = \"ios()\"\nval b = \"\"\"\nlinuxX64()\n\"\"\"\nval c = \"${name(\"}\")} jvm()\"\ndone('it\\'s jvm()')\n";
    assert_eq!(told(script), ["8 done(it\\'s jvm()) in "]);
}

#[test]
fn a_string_that_is_not_closed_ends_with_its_line() {
    assert_eq!(told("val a = \"open\njvm()\n"), ["1 jvm in "]);
    assert_eq!(told("val a = \""), [""; 0]);
    assert_eq!(told("a(\"\"\"never"), ["0 a(never) in "]);
}

#[test]
fn type_arguments_belong_to_the_call() {
    assert_eq!(told("tasks.register<Copy>(\"docs\") { into(1) }"), ["0 tasks.register(docs) in ", "0 into in tasks.register"]);
    assert_eq!(told("configure<Map<String, *>> { a() }"), ["0 configure in ", "0 a in configure"]);
    assert_eq!(told("a < b(1)"), ["0 b in "]);
}

#[test]
fn a_condition_belongs_to_the_block_around_it() {
    assert_eq!(told("kotlin { if (onMac) { iosX64() } else { jvm() } }")[2..], ["0 iosX64 in kotlin", "0 else in kotlin", "0 jvm in kotlin"]);
}

#[test]
fn what_a_property_is_delegated_to_counts_without_parentheses() {
    assert_eq!(
        told("val docs by tasks.registering\nval more by tasks.creating(Copy::class) { }"),
        ["0 docs=tasks.registering in ", "1 more=tasks.creating in "]
    );
}

#[test]
fn groovys_task_is_a_call_with_its_name() {
    assert_eq!(told("task docs {\n}\ntask copy(type: Copy)\n")[0], "0 task(docs) in ");
    assert_eq!(told("task copy(type: Copy)\n")[0], "0 task(copy) in ");
}

#[test]
fn unbalanced_marks_are_survived() {
    assert_eq!(told("} ) jvm() ( {"), ["0 jvm in "]);
    assert_eq!(told("a <"), [""; 0]);
    assert_eq!(told("`open"), [""; 0]);
}
