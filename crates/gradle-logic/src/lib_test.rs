use super::*;

/// A project of `files`, with an empty module `shared`.
fn project(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (path, text) in files {
        let file = dir.path().join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    dir
}

/// The targets the code of the module `shared` declares, in this order; `None`
/// if it is not multiplatform.
fn targets_of_shared(files: &[(&str, &str)]) -> Option<Vec<&'static str>> {
    let dir = project(files);
    let build = BuildLogic::new(dir.path()).multiplatform_build(&dir.path().join("shared"))?;
    Some(["jvm(", "js {", "iosArm64(", "iosX64(", "linuxX64("].into_iter().filter(|call| build.contains(call)).collect())
}

const INCLUDED: (&str, &str) = ("settings.gradle.kts", "pluginManagement {\n    includeBuild(\"build-logic\")\n}\n// includeBuild(\"old\")\ninclude(\":shared\")\n");
const LIBRARY: &str = "plugins { id(\"org.jetbrains.kotlin.multiplatform\") }\nkotlin {\n    allTargets()\n}\n";
const TARGETS: &str = "\
package app

import org.jetbrains.kotlin.gradle.dsl.KotlinMultiplatformExtension

fun KotlinMultiplatformExtension.allTargets() {
    jvm(\"desktop\")
    appleTargets()
}

private fun KotlinMultiplatformExtension.appleTargets() = listOf(iosArm64(), iosX64())

fun KotlinMultiplatformExtension.webTargets() {
    js { browser() }
}
";

#[test]
fn a_script_plugin_of_an_included_build_gives_its_targets() {
    let files = [
        INCLUDED,
        ("build-logic/build.gradle.kts", "plugins { `kotlin-dsl` }\n"),
        ("build-logic/src/main/kotlin/app.library.gradle.kts", LIBRARY),
        ("build-logic/src/main/kotlin/Targets.kt", TARGETS),
        ("shared/build.gradle.kts", "plugins {\n    id(\"app.library\")\n}\n"),
    ];
    // Not `webTargets`, which nothing calls.
    assert_eq!(targets_of_shared(&files).unwrap(), ["jvm(", "iosArm64(", "iosX64("]);
}

#[test]
fn a_script_plugin_of_build_src_may_have_a_package_and_a_backquoted_id() {
    let script = format!("package app.plugins\n\n{LIBRARY}");
    let files = [
        ("buildSrc/src/main/kotlin/app/plugins/library.gradle.kts", script.as_str()),
        ("buildSrc/src/main/kotlin/Targets.kt", TARGETS),
        ("shared/build.gradle.kts", "plugins { `app.plugins.library` }\n"),
    ];
    assert_eq!(targets_of_shared(&files).unwrap(), ["jvm(", "iosArm64(", "iosX64("]);
}

#[test]
fn a_plugin_class_is_found_by_its_registration_and_the_version_catalog() {
    let class = "\
class LibraryPlugin : Plugin<Project> {
    override fun apply(target: Project) = with(target) {
        pluginManager.apply(\"org.jetbrains.kotlin.multiplatform\")
        extensions.configure<KotlinMultiplatformExtension> {
            jvm()
            linuxX64()
        }
    }
}
";
    let registered = "\
gradlePlugin {
    plugins {
        register(\"android\") {
            id = \"app.android\"
            implementationClass = \"app.AndroidPlugin\"
        }
        register(\"library\") {
            id = \"app.kmp.library\"
            implementationClass = \"app.LibraryPlugin\"
        }
    }
}
";
    let catalog = "[versions]\nkotlin = \"2.4.0\"\n\n[plugins]\napp-kmp-library = { id = \"app.kmp.library\", version = \"unspecified\" }\napp-android = \"app.android:1\"\n\n[bundles]\n";
    let build = |plugin: &'static str| {
        targets_of_shared(&[
            INCLUDED,
            ("gradle/libs.versions.toml", catalog),
            ("build-logic/convention/build.gradle.kts", registered),
            ("build-logic/convention/src/main/kotlin/app/LibraryPlugin.kt", class),
            ("build-logic/convention/src/main/kotlin/app/AndroidPlugin.kt", "class AndroidPlugin : Plugin<Project> {}\n"),
            ("shared/build.gradle.kts", plugin),
        ])
    };
    assert_eq!(build("plugins { alias(libs.plugins.app.kmp.library) }\n").unwrap(), ["jvm(", "linuxX64("]);
    assert_eq!(build("plugins { alias(libs.plugins.app.android) }\n"), None);
}

#[test]
fn targets_a_function_declares_count_where_the_module_applies_the_plugin_itself() {
    let build = "plugins { kotlin(\"multiplatform\") }\nkotlin { webTargets() }\n";
    let files = [("buildSrc/src/main/kotlin/Targets.kt", TARGETS), ("shared/build.gradle.kts", build)];
    assert_eq!(targets_of_shared(&files).unwrap(), ["js {"]);
}

#[test]
fn a_module_may_declare_some_of_its_targets_itself() {
    let build = "plugins { kotlin(\"multiplatform\") }\nkotlin { jvm(); webTargets() }\n";
    let files = [("buildSrc/src/main/kotlin/Targets.kt", TARGETS), ("shared/build.gradle.kts", build)];
    assert_eq!(targets_of_shared(&files).unwrap(), ["jvm(", "js {"]);
}

#[test]
fn an_ordinary_module_beside_multiplatform_build_logic_stays_one() {
    let files = [
        INCLUDED,
        ("build-logic/build.gradle.kts", "plugins { `kotlin-dsl` }\n"),
        ("build-logic/src/main/kotlin/app.library.gradle.kts", LIBRARY),
        ("shared/build.gradle.kts", "plugins { id(\"app.library.jvm\"); kotlin(\"jvm\") }\n// id(\"app.library\")\n"),
    ];
    assert_eq!(targets_of_shared(&files), None);
    assert_eq!(targets_of_shared(&[INCLUDED]), None, "no build file at all");
}

/// Functions that call each other, which would otherwise be followed for ever.
#[test]
fn build_logic_that_uses_itself_is_read_once() {
    let looping = "fun KotlinMultiplatformExtension.a() {\n    b()\n    jvm()\n}\nfun KotlinMultiplatformExtension.b() = a()\n";
    let build = "plugins { kotlin(\"multiplatform\") }\nkotlin { a() }\n";
    let files = [("buildSrc/src/main/kotlin/Targets.kt", looping), ("shared/build.gradle.kts", build)];
    assert_eq!(targets_of_shared(&files).unwrap(), ["jvm("]);
}

/// A library taken in with its sources is no build logic, but for the module of
/// it that makes a plugin.
#[test]
fn only_the_modules_of_an_included_build_that_make_plugins_are_read() {
    let dir = project(&[
        ("settings.gradle.kts", "includeBuild(\"library\")\n"),
        ("library/build.gradle.kts", "plugins { kotlin(\"jvm\") }\n"),
        ("library/core/src/main/kotlin/Core.kt", "fun core() {}\n"),
        ("library/plugin/build.gradle.kts", "plugins { `java-gradle-plugin` }\n"),
        ("library/plugin/src/main/kotlin/Plugin.kt", "fun plugin() {}\n"),
    ]);
    let names: Vec<String> = parts_of(dir.path(), &builds_of(dir.path()), &[])
        .into_iter()
        .filter_map(|part| match part.used_by {
            Use::Name(name) => Some(name),
            Use::Plugin { .. } => None,
        })
        .collect();
    assert_eq!(names, ["plugin"]);
}

/// The build that registers a plugin names it, which does not make it a module
/// that uses it.
#[test]
fn the_builds_the_logic_is_in_are_told_from_the_modules() {
    let dir = project(&[
        ("settings.gradle.kts", "includeBuild(\"gradle/build-logic\")\n"),
        ("gradle/build-logic/build.gradle.kts", "gradlePlugin { }\n"),
        ("buildSrc/build.gradle.kts", "plugins { `kotlin-dsl` }\n"),
        ("shared/build.gradle.kts", ""),
    ]);
    let logic = BuildLogic::new(dir.path());
    let is_other = |name: &str| logic.is_other_build(&dir.path().join(name));
    assert_eq!(["gradle/build-logic", "buildSrc", "gradle", "shared"].map(is_other), [true, true, false, false]);
}

/// JetBrains' own project wizard calls the plugin `kotlinMultiplatform`.
#[test]
fn the_plugin_is_known_by_its_name_in_the_version_catalog() {
    let is_multiplatform = |catalog: &str, plugins: &str| {
        let dir = project(&[("gradle/libs.versions.toml", catalog), ("shared/build.gradle.kts", &format!("plugins {{\n    {plugins}\n}}\n"))]);
        BuildLogic::new(dir.path()).names_multiplatform(&dir.path().join("shared"))
    };
    let named = |alias: &str| format!("[plugins]\n{alias} = {{ id = \"org.jetbrains.kotlin.multiplatform\", version.ref = \"kotlin\" }}\n");
    assert!(is_multiplatform(&named("kotlinMultiplatform"), "alias(libs.plugins.kotlinMultiplatform)"));
    assert!(is_multiplatform(&named("kmp"), "alias(libs.plugins.kmp)"));
    assert!(is_multiplatform("", "alias(libs.plugins.kotlin.multiplatform)"), "a catalog that is not read");
    assert!(is_multiplatform("", "id 'org.jetbrains.kotlin.multiplatform'"));

    assert!(!is_multiplatform(&named("kmp"), "alias(libs.plugins.kmp) apply false"));
    let compose = "[plugins]\ncomposeMultiplatform = { id = \"org.jetbrains.compose\", version = \"1\" }\n";
    assert!(!is_multiplatform(compose, "kotlin(\"jvm\")\n    alias(libs.plugins.composeMultiplatform)"));
    assert!(!is_multiplatform("", "kotlin(\"jvm\")\n    alias(libs.plugins.compose.multiplatform)"));
}

#[test]
fn a_module_has_the_path_gradle_calls_it_by() {
    let dir = project(&[("settings.gradle.kts", "includeBuild(\"gradle/logic\")\n"), ("gradle/logic/plugins/build.gradle.kts", "")]);
    let logic = BuildLogic::new(dir.path());
    let path = |name: &str| logic.project_path(&dir.path().join(name)).unwrap();
    assert_eq!([path(""), path("shared"), path("libs/core"), path("gradle/logic/plugins")], ["", ":shared", ":libs:core", ":logic:plugins"]);
    assert_eq!(logic.project_path(Path::new("/elsewhere")), None);
}
