use std::path::PathBuf;

use super::*;

const POM: &str = "<project>\n  <artifactId>app</artifactId>\n</project>\n";

/// A module with `build_file`, and the search for `import` in the file at `path`.
fn search_for(build_file: (&str, &str), path: &str, import: &str) -> (tempfile::TempDir, Option<LibrarySearch>) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(dir.path().join(build_file.0), build_file.1).unwrap();
    let source = format!("package com.acme.shop;\n\nimport {import};\n");
    let language = if path.ends_with(".kt") { KOTLIN } else { JAVA };
    let search = search(language, &file, &source, source.find("import").unwrap() + 7);
    (dir, search)
}

const MAIN: &str = "src/main/java/com/acme/shop/Task.java";

fn name_searched(import: &str) -> Option<String> {
    search_for(("pom.xml", POM), MAIN, import).1.map(|search| search.name)
}

#[test]
fn an_import_nobody_knows_is_searched_for_by_its_class() {
    assert_eq!(name_searched("org.jsoup.Jsoup").as_deref(), Some("org.jsoup.Jsoup"));
    assert_eq!(name_searched("static org.jsoup.Jsoup.parse").as_deref(), Some("org.jsoup.Jsoup"));
    assert_eq!(name_searched("org.jsoup.Connection.Response").as_deref(), Some("org.jsoup.Connection"));
    let (_dir, search) = search_for(("pom.xml", POM), MAIN, "org.jsoup.Jsoup");
    assert_eq!(search.unwrap().title[0].text, "Search Maven Central for Jsoup");
}

#[test]
fn what_no_search_can_find_is_not_offered() {
    let own = "com.acme.shop.orders.Order";
    for import in ["java.util.Lisst", "kotlin.Resullt", own, "lombok.Data", "org.jsoup.*", "org.jsoup.parse"] {
        assert_eq!(name_searched(import), None, "{import}");
    }
    let (_dir, of_a_function) = search_for(("pom.xml", POM), "src/main/kotlin/A.kt", "kotlinx.coroutines.launch");
    assert_eq!(of_a_function.unwrap().name, "kotlinx.coroutines.launch");
}

#[test]
fn the_account_is_part_of_whose_a_package_is() {
    let source = "package io.github.me.app\n";
    assert!(is_of_the_project("io.github.me.other.A", source));
    assert!(!is_of_the_project("io.github.them.A", source));
}

/// An answer of the search with `modules`, `group:artifact` for each version.
fn reply(modules: &[&str]) -> String {
    let documents: Vec<_> = modules
        .iter()
        .map(|module| module.split_once(':').unwrap())
        .map(|(group, artifact)| serde_json::json!({ "g": group, "a": artifact, "v": "1" }))
        .collect();
    serde_json::json!({ "response": { "docs": documents } }).to_string()
}

#[test]
fn the_library_itself_comes_before_those_with_a_copy_of_it() {
    let ranked = |class: &str, modules: &[&str]| ranked(&modules.iter().map(|module| module.to_string()).collect::<Vec<_>>(), class).remove(0);
    let copies = ["org.wso2.orbit.org.mapstruct:mapstruct", "com.gitee.jmash:mapstruct", "org.mapstruct:mapstruct-jdk8", "org.mapstruct:mapstruct"];
    assert_eq!(ranked("org.mapstruct.Mapper", &copies), "org.mapstruct:mapstruct");
    let hikari = ["com.zaxxer:HikariCP-java6", "com.zaxxer:HikariCP", "com.zaxxer:HikariCP"];
    assert_eq!(ranked("com.zaxxer.hikari.HikariDataSource", &hikari), "com.zaxxer:HikariCP");
    assert_eq!(ranked("software.amazon.awssdk.services.s3.S3Client", &["software.amazon.awssdk:bundle", "software.amazon.awssdk:s3"]), "software.amazon.awssdk:s3");
}

#[test]
fn the_search_leaves_out_the_copies() {
    let asked = |class: &str| {
        let urls = search_urls(class);
        urls.iter().map(|url| url.split("q=").nth(1).unwrap().split('&').next().unwrap().to_string()).collect::<Vec<_>>()
    };
    let hikari = "fc:com.zaxxer.hikari.HikariDataSource%20AND%20";
    assert_eq!(asked("com.zaxxer.hikari.HikariDataSource"), [format!("{hikari}g:com.zaxxer*"), format!("{hikari}a:zaxxer*")]);
    let okhttp = "fc:okhttp3.OkHttpClient%20AND%20";
    assert_eq!(asked("okhttp3.OkHttpClient"), [format!("{okhttp}g:okhttp3*"), format!("{okhttp}a:okhttp*")]);
}

#[test]
fn an_unfinished_version_gives_way_to_a_finished_one() {
    let metadata = |release: &str, versions: &[&str]| {
        let versions: String = versions.iter().map(|version| format!("<version>{version}</version>")).collect();
        newest_version(&format!("<metadata><versioning><release>{release}</release><versions>{versions}</versions></versioning></metadata>"))
    };
    assert_eq!(metadata("33.4.8-jre", &["33.4.8-android", "33.4.8-jre"]).as_deref(), Some("33.4.8-jre"));
    assert_eq!(metadata("2.0.0-RC1", &["1.9.0", "2.0.0-M2", "2.0.0-RC1"]).as_deref(), Some("1.9.0"));
    assert_eq!(metadata("0.1-alpha3", &["0.1-alpha3"]).as_deref(), Some("0.1-alpha3"));
    assert_eq!(metadata("0.9.1-0.6.x-compat", &["0.9.1", "0.9.1-0.6.x-compat"]).as_deref(), Some("0.9.1"));
    assert_eq!(newest_version("<html>"), None);
}

/// What `fetch` answers: the search's reply, then a metadata for any artifact.
fn fetch(url: &str) -> Result<String, String> {
    if url.contains("solrsearch") {
        return Ok(reply(&["org.jsoup:jsoup", "com.github.hazendaz.jsoup:jsoup"]));
    }
    if url.ends_with("/spring-boot-dependencies-4.2.0.pom") {
        return Ok("<dependency><groupId>org.jsoup</groupId><artifactId>jsoup</artifactId><version>1</version></dependency>\
                   <dependency><groupId>com.fasterxml.jackson</groupId><artifactId>jackson-bom</artifactId></dependency>"
            .to_string());
    }
    Ok("<metadata><release>1.2.3</release></metadata>".to_string())
}

fn found_with(build_file: (&str, &str), path: &str, import: &str) -> Vec<(String, String)> {
    let (dir, search) = search_for(build_file, path, import);
    let fixes = found(&search.unwrap(), &fetch).unwrap();
    let text = |fix: &ProjectFix| {
        assert_eq!(fix.file, Some(dir.path().join(build_file.0)));
        super::super::apply(fix, build_file.1).expect("the fix applies")
    };
    fixes.iter().map(|fix| (fix.title[0].text.clone(), text(fix))).collect()
}

#[test]
fn what_is_found_can_be_added() {
    let offers = found_with(("pom.xml", POM), MAIN, "org.jsoup.Jsoup");
    let titles: Vec<&str> = offers.iter().map(|(title, _)| title.as_str()).collect();
    assert_eq!(titles, ["Add org.jsoup:jsoup to pom.xml", "Add com.github.hazendaz.jsoup:jsoup to pom.xml"]);
    let dependency = "<groupId>org.jsoup</groupId>\n      <artifactId>jsoup</artifactId>\n      <version>1.2.3</version>\n    </dependency>";
    assert!(offers[0].1.contains(dependency), "{}", offers[0].1);
    assert!(offers[1].1.contains("<groupId>com.github.hazendaz.jsoup</groupId>"), "{}", offers[1].1);

    let of_a_test = found_with(("build.gradle", ""), "src/test/java/A.java", "org.jsoup.Jsoup");
    assert!(of_a_test[0].1.contains("testImplementation 'org.jsoup:jsoup:1.2.3'"), "{}", of_a_test[0].1);
}

#[test]
fn a_version_spring_boot_decides_is_left_to_it() {
    let pom = "<project>\n  <parent>\n    <groupId>org.springframework.boot</groupId>\n    <artifactId>spring-boot-starter-parent</artifactId>\n    <version>4.2.0</version>\n  </parent>\n  <artifactId>app</artifactId>\n</project>\n";
    let offers = found_with(("pom.xml", pom), MAIN, "org.jsoup.Jsoup");
    assert!(offers[0].1.contains("<artifactId>jsoup</artifactId>\n    </dependency>"), "{}", offers[0].1);
    assert!(offers[1].1.contains("<version>1.2.3</version>"), "another library of that name is not in its list");
    let list = fetch("/spring-boot-dependencies-4.2.0.pom").unwrap();
    assert!(manages(&list, "com.fasterxml.jackson.core", "jackson-databind"));
    assert!(!manages(&list, "org.jsoup", "jsoup-extra"));
}

#[test]
fn a_multiplatform_library_goes_to_the_shared_code_too() {
    let script = "plugins {\n    kotlin(\"multiplatform\") version \"2.4.0\"\n}\nkotlin {\n    jvm()\n}\n";
    let offers = found_with(("build.gradle.kts", script), "src/commonMain/kotlin/A.kt", "kotlinx.coroutines.launch");
    assert_eq!(offers.len(), 1);
    assert!(offers[0].1.contains("commonMain.dependencies {\n            implementation(\"org.jetbrains.kotlinx:kotlinx-coroutines-core:1.2.3\")"), "{}", offers[0].1);
}

#[test]
fn a_search_that_cannot_be_made_says_why() {
    let (_dir, search) = search_for(("pom.xml", POM), MAIN, "org.jsoup.Jsoup");
    let search = search.unwrap();
    assert_eq!(found(&search, &|_| Err("offline".to_string())), Err("offline".to_string()));
    assert!(found(&search, &|_| Ok("<html>".to_string())).is_err());
    let one_too_slow = |url: &str| if url.contains("a:jsoup") { Err("timeout".to_string()) } else { fetch(url) };
    assert_eq!(found(&search, &one_too_slow).unwrap().len(), 2);
    let gone = LibrarySearch { file: PathBuf::from("/nowhere/A.java"), ..search };
    assert_eq!(found(&gone, &fetch), Ok(Vec::new()));
}

#[test]
fn widely_used_libraries_are_told_by_the_longest_package() {
    assert_eq!(widely_used("kotlinx.coroutines.test.runTest"), Some("org.jetbrains.kotlinx:kotlinx-coroutines-test"));
    assert_eq!(widely_used("okhttp3.OkHttpClient"), Some("com.squareup.okhttp3:okhttp"));
    assert_eq!(widely_used("okhttp.A"), None);
}

/// Needs the network: that each of them is where the table says.
#[test]
#[ignore = "asks Maven Central"]
fn every_widely_used_library_is_on_maven_central() {
    std::thread::scope(|scope| {
        for (_, module) in WIDELY_USED {
            scope.spawn(move || {
                let (group, artifact) = module.split_once(':').unwrap();
                let url = format!("{REPOSITORY}/{}/{artifact}/maven-metadata.xml", group.replace('.', "/"));
                let output = std::process::Command::new("curl").args(["-sf", "-m", "30", &url]).output().unwrap();
                let version = newest_version(&String::from_utf8_lossy(&output.stdout));
                println!("{module} {version:?}");
                assert!(version.is_some(), "{module}");
            });
        }
    });
}

/// Needs the network: the whole way, with the real search.
#[test]
#[ignore = "asks Maven Central"]
fn real_searches_find_the_library_first() {
    let get = |url: &str| {
        let output = std::process::Command::new("curl").args(["-sf", "-m", "45", url]).output().map_err(|err| err.to_string())?;
        if output.status.success() { Ok(String::from_utf8_lossy(&output.stdout).into_owned()) } else { Err(format!("{}: {url}", output.status)) }
    };
    for (class, library) in [
        ("org.jsoup.Jsoup", "org.jsoup:jsoup"),
        ("org.modelmapper.ModelMapper", "org.modelmapper:modelmapper"),
        ("com.zaxxer.hikari.HikariDataSource", "com.zaxxer:HikariCP"),
        ("com.google.common.collect.ImmutableList", "com.google.guava:guava"),
    ] {
        let (_dir, search) = search_for(("pom.xml", POM), MAIN, class);
        let found = found(&search.unwrap(), &get).unwrap();
        println!("{class}: {:?}", found.iter().map(|fix| (&fix.title[0].text, &fix.id)).collect::<Vec<_>>());
        assert!(found[0].title[0].text.contains(&format!("{library} ")), "{class}");
    }
}
