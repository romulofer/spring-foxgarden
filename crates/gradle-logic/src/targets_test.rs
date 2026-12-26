use super::*;

fn names(code: &str) -> Vec<String> {
    targets(code).into_iter().map(|target| target.name).collect()
}

fn test_tasks(code: &str) -> Vec<String> {
    targets(code).iter().filter_map(|target| target.test_task().map(str::to_string)).collect()
}

#[test]
fn reads_the_targets_a_build_file_declares() {
    let build = "\
kotlin {
    jvm()
    js(IR) { browser() }
    wasmJs { browser() }
    iosArm64()
    iosX64 { binaries.framework() }
    linuxX64()
    // macosArm64()
    androidTarget()
    sourceSets { val commonMain by getting }
}
";
    assert_eq!(names(build), ["jvm", "js", "wasmJs", "iosArm64", "iosX64", "linuxX64", "android"]);
}

#[test]
fn a_renamed_target_gives_its_tasks_the_new_name() {
    for build in ["kotlin { jvm(\"desktop\") }", "kotlin { jvm('desktop') { } }"] {
        assert_eq!(names(build), ["desktop"]);
        assert_eq!(test_tasks(build), ["desktopTest"]);
        assert_eq!(targets(build)[0].compile_task, "desktopMainClasses");
    }
}

#[test]
fn words_that_only_contain_a_target_name_do_not_count() {
    let code = "val jvmTarget = 17\nconfigure(jvmToolchain(17))\nval x = iosVersion\nfoo.js = 1\niosTargets()\nkotlin(\"jvm\")\n";
    assert!(names(code).is_empty());
}

/// Those of a device have no such task: Gradle refuses `iosArm64Test`.
#[test]
fn only_a_native_target_that_runs_on_a_computer_has_tests() {
    let code = "iosArm64(); iosX64(); iosSimulatorArm64(); macosArm64(); linuxX64(); linuxArm64(); mingwX64(); watchosArm64(); androidNativeX64()";
    assert_eq!(test_tasks(code), ["iosX64Test", "iosSimulatorArm64Test", "macosArm64Test", "linuxX64Test", "mingwX64Test"]);
    assert_eq!(names(code).len(), 9);
}

#[test]
fn a_javascript_targets_tests_run_in_its_environments() {
    let of = |code: &str| {
        let target = targets(code).remove(0);
        (target.reporting_tasks(), target.filtered_test_task().unwrap(), target.has_browser())
    };
    let tasks = |names: &[&str]| names.iter().map(|name| name.to_string()).collect::<Vec<_>>();
    assert_eq!(of("js { browser(); nodejs() }"), (tasks(&["jsNodeTest", "jsBrowserTest"]), "jsNodeTest".to_string(), true));
    assert_eq!(of("js(IR) { browser { } }"), (tasks(&["jsBrowserTest"]), "jsBrowserTest".to_string(), true));
    // Said in a way that is not read.
    assert_eq!(of("js { ours() }").0, ["jsNodeTest", "jsD8Test", "jsBrowserTest"]);
}

#[test]
fn an_environment_outside_of_a_javascript_target_is_not_attributed_to_it() {
    assert!(!targets("kotlin {\n    js()\n    jvm()\n    browser()\n}\n")[0].has_browser());
}

#[test]
fn an_android_target_has_the_tests_its_plugin_runs_on_the_computer() {
    assert_eq!(test_tasks("kotlin { androidTarget { } }\nandroid { namespace = \"a\" }"), ["testDebugUnitTest"]);
    assert_eq!(names("kotlin { androidTarget { } }\nandroid { namespace = \"a\" }"), ["android"]);
    assert_eq!(targets("androidTarget()")[0].compile_task, "compileDebugKotlinAndroid");
    // The plugin for multiplatform libraries, which has such tests only if told.
    for block in ["android", "androidLibrary"] {
        assert_eq!(test_tasks(&format!("kotlin {{ {block} {{ withHostTest {{ }} }} }}")), ["testAndroidHostTest"]);
        let without = targets(&format!("kotlin {{ {block} {{ namespace = \"a\" }} }}"));
        assert_eq!((without[0].test_task(), without[0].compile_task.as_str()), (None, "compileAndroidMain"));
    }
}

/// `testFreeDebugUnitTest` and so on: none stands for all of them.
#[test]
fn an_android_target_with_flavors_has_no_test_task_of_a_known_name() {
    let code = "kotlin { androidTarget() }\nandroid { productFlavors { create(\"free\") { } } }";
    assert_eq!(test_tasks(code), [""; 0]);
}

#[test]
fn each_target_has_a_line_and_the_block_stands_for_all() {
    let script = "plugins { }\nkotlin {\n    jvm(\"desktop\")\n    iosArm64()\n    js {\n        nodejs()\n    }\n}\n";
    let found: Vec<String> = test_task_lines(script).into_iter().map(|(line, task)| format!("{line} {task}")).collect();
    assert_eq!(found, ["1 allTests", "2 desktopTest", "4 jsTest"]);
    assert_eq!(test_task_lines("kotlin { jvm(); js() }"), [(0, "allTests".to_string())]);
}

#[test]
fn a_script_without_targets_of_its_own_module_has_no_such_lines() {
    for script in ["kotlin { jvmToolchain(21) }", "subprojects { kotlin { jvm() } }", "plugins { kotlin(\"jvm\") }"] {
        assert_eq!(test_task_lines(script), [], "{script}");
    }
}
