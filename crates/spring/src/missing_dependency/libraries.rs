//! The libraries offered, and the types, annotations and methods each brings.

/// Written where nothing manages Lombok's version for the project.
pub(super) const LOMBOK_VERSION: &str = "1.18.48";

/// The first release whose `javac` runs a processor found on the classpath
/// only when told to.
pub(crate) const PROCESSING_OFF_BY_DEFAULT: u32 = 23;

/// How a dependency is used, which decides its Maven scope and its Gradle
/// configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Usage {
    Compile,
    Test,
    /// Runs inside the compiler and is not needed afterwards.
    AnnotationProcessor,
}

pub(crate) struct Library<'a> {
    /// The packages it provides, their subpackages included. None for one that was
    /// searched for.
    pub(super) packages: &'a [&'a str],
    pub(super) group: &'a str,
    pub artifact: &'a str,
    pub(super) usage: Usage,
    /// Written when nothing manages the version. `None`: offered only where
    /// Spring Boot does.
    pub(super) version: Option<&'a str>,
}

pub(super) const BOOT: &str = "org.springframework.boot";

/// `spring-boot-starter-web`'s name from Spring Boot 4 on.
pub(super) const WEB_STARTER_BOOT_4: &str = "spring-boot-starter-webmvc";

pub(super) const TEST_STARTER: &str = "spring-boot-starter-test";

pub(crate) const LOMBOK: Library<'static> = Library {
    packages: &["lombok"],
    group: "org.projectlombok",
    artifact: "lombok",
    usage: Usage::AnnotationProcessor,
    version: Some(LOMBOK_VERSION),
};

pub(super) const LIBRARIES: &[Library<'static>] = &[
    LOMBOK,
    starter(&["org.springframework.web", "org.springframework.http"], "spring-boot-starter-web", Usage::Compile),
    starter(&["org.springframework.web.reactive"], "spring-boot-starter-webflux", Usage::Compile),
    starter(&["jakarta.persistence", "org.springframework.data.jpa"], "spring-boot-starter-data-jpa", Usage::Compile),
    starter(&["jakarta.validation"], "spring-boot-starter-validation", Usage::Compile),
    starter(&["org.springframework.security"], "spring-boot-starter-security", Usage::Compile),
    starter(&["org.springframework.boot.actuate"], "spring-boot-starter-actuator", Usage::Compile),
    starter(
        &[
            "org.junit.jupiter",
            "org.assertj",
            "org.hamcrest",
            "org.mockito",
            "org.springframework.test",
            "org.springframework.boot.test",
        ],
        TEST_STARTER,
        Usage::Test,
    ),
    Library {
        packages: &["org.springframework.security.test"],
        group: "org.springframework.security",
        artifact: "spring-security-test",
        usage: Usage::Test,
        version: None,
    },
];

/// The artifacts the test starter's packages come from, for a module that
/// declares one by itself. The language server does not tell: jdt.ls has no
/// quick fix for a static method's import.
pub(super) const TEST_LIBRARIES: &[(&str, &[&str])] = &[
    ("org.junit.jupiter", &["junit-jupiter", "junit-jupiter-api"]),
    ("org.assertj", &["assertj-core"]),
    ("org.hamcrest", &["hamcrest", "hamcrest-library"]),
    ("org.mockito", &["mockito-core", "mockito-junit-jupiter"]),
    ("org.springframework.test", &["spring-test"]),
    ("org.springframework.security.test", &["spring-security-test"]),
];

/// JUnit's assertions that Kotlin has functions of its own for, right in
/// `org.junit.jupiter.api`: they take a type argument and a lambda.
pub(super) const KOTLIN_ASSERTIONS: &[&str] =
    &["assertAll", "assertDoesNotThrow", "assertThrows", "assertTimeout", "assertTimeoutPreemptively"];

pub(super) const fn starter(packages: &'static [&'static str], artifact: &'static str, usage: Usage) -> Library<'static> {
    Library {
        packages,
        group: BOOT,
        artifact,
        usage,
        version: None,
    }
}

/// Annotations recognized without an import. Lombok's are listed in `lombok`
/// and Spring's own in `annotations`.
pub(super) const ANNOTATIONS: &[&str] = &[
    "jakarta.persistence.Embeddable",
    "jakarta.persistence.Entity",
    "jakarta.persistence.GeneratedValue",
    "jakarta.persistence.JoinColumn",
    "jakarta.persistence.JoinTable",
    "jakarta.persistence.ManyToMany",
    "jakarta.persistence.ManyToOne",
    "jakarta.persistence.MappedSuperclass",
    "jakarta.persistence.OneToMany",
    "jakarta.persistence.OneToOne",
    "jakarta.validation.Valid",
    "jakarta.validation.constraints.DecimalMax",
    "jakarta.validation.constraints.DecimalMin",
    "jakarta.validation.constraints.Digits",
    "jakarta.validation.constraints.Email",
    "jakarta.validation.constraints.Future",
    "jakarta.validation.constraints.FutureOrPresent",
    "jakarta.validation.constraints.Max",
    "jakarta.validation.constraints.Min",
    "jakarta.validation.constraints.NotBlank",
    "jakarta.validation.constraints.NotEmpty",
    "jakarta.validation.constraints.NotNull",
    "jakarta.validation.constraints.Past",
    "jakarta.validation.constraints.PastOrPresent",
    "jakarta.validation.constraints.Pattern",
    "jakarta.validation.constraints.Positive",
    "jakarta.validation.constraints.PositiveOrZero",
    "jakarta.validation.constraints.Size",
    "org.springframework.security.access.prepost.PostAuthorize",
    "org.springframework.security.access.prepost.PreAuthorize",
    "org.springframework.security.config.annotation.method.configuration.EnableMethodSecurity",
    "org.springframework.security.config.annotation.web.configuration.EnableWebSecurity",
    "org.springframework.security.test.context.support.WithMockUser",
    "org.junit.jupiter.api.AfterAll",
    "org.junit.jupiter.api.AfterEach",
    "org.junit.jupiter.api.BeforeAll",
    "org.junit.jupiter.api.BeforeEach",
    "org.junit.jupiter.api.Disabled",
    "org.junit.jupiter.api.DisplayName",
    "org.junit.jupiter.api.Nested",
    "org.junit.jupiter.api.Test",
    "org.junit.jupiter.api.extension.ExtendWith",
    "org.junit.jupiter.params.ParameterizedTest",
    "org.junit.jupiter.params.provider.CsvSource",
    "org.junit.jupiter.params.provider.ValueSource",
    "org.mockito.Captor",
    "org.mockito.InjectMocks",
    "org.mockito.Mock",
    "org.mockito.Spy",
    "org.springframework.boot.test.context.SpringBootTest",
    "org.springframework.test.context.ActiveProfiles",
    "org.springframework.test.context.TestPropertySource",
];

/// Annotations other libraries have one of the same name of (Spring Data's
/// `@Id`): the likeliest one, named in full in the fix's title, as
/// `lombok::SHARED_ANNOTATIONS` are. The editor lists an import the server
/// knows of before it.
pub(super) const SHARED_ANNOTATIONS: &[&str] = &[
    "jakarta.persistence.Column",
    "jakarta.persistence.Id",
    "jakarta.persistence.Table",
    "jakarta.persistence.Version",
    "org.springframework.data.jpa.repository.Query",
];

/// Static methods recognized without an import, in Java. In Kotlin only AssertJ's
/// bring in their library: it has its own `when`, `assertEquals` and Mockito
/// functions. JUnit's and AssertJ's `fail`
/// is left out, and so are MockMvc's (`get`, `status`), whose names say too
/// little.
pub(super) const STATIC_METHODS: &[&str] = &[
    "org.assertj.core.api.Assertions.assertThat",
    "org.assertj.core.api.Assertions.assertThatCode",
    "org.assertj.core.api.Assertions.assertThatExceptionOfType",
    "org.assertj.core.api.Assertions.assertThatNoException",
    "org.assertj.core.api.Assertions.assertThatThrownBy",
    "org.junit.jupiter.api.Assertions.assertAll",
    "org.junit.jupiter.api.Assertions.assertArrayEquals",
    "org.junit.jupiter.api.Assertions.assertDoesNotThrow",
    "org.junit.jupiter.api.Assertions.assertEquals",
    "org.junit.jupiter.api.Assertions.assertFalse",
    "org.junit.jupiter.api.Assertions.assertInstanceOf",
    "org.junit.jupiter.api.Assertions.assertIterableEquals",
    "org.junit.jupiter.api.Assertions.assertNotEquals",
    "org.junit.jupiter.api.Assertions.assertNotNull",
    "org.junit.jupiter.api.Assertions.assertNotSame",
    "org.junit.jupiter.api.Assertions.assertNull",
    "org.junit.jupiter.api.Assertions.assertSame",
    "org.junit.jupiter.api.Assertions.assertThrows",
    "org.junit.jupiter.api.Assertions.assertTimeout",
    "org.junit.jupiter.api.Assertions.assertTrue",
    "org.mockito.BDDMockito.given",
    "org.mockito.Mockito.doAnswer",
    "org.mockito.Mockito.doNothing",
    "org.mockito.Mockito.doReturn",
    "org.mockito.Mockito.doThrow",
    "org.mockito.Mockito.mock",
    "org.mockito.Mockito.never",
    "org.mockito.Mockito.spy",
    "org.mockito.Mockito.times",
    "org.mockito.Mockito.verify",
    "org.mockito.Mockito.verifyNoInteractions",
    "org.mockito.Mockito.verifyNoMoreInteractions",
    "org.mockito.Mockito.when",
];

/// More static methods, whose names say too little to add a library for, but
/// which a test that has the library is likely to mean.
pub(super) const MORE_STATIC_METHODS: &[(&str, &[&str])] = &[
    ("org.assertj.core.api.Assertions", &["entry", "fail", "tuple", "within"]),
    (
        "org.junit.jupiter.api.Assertions",
        &["assertLinesMatch", "assertThrowsExactly", "assertTimeoutPreemptively", "fail"],
    ),
    ("org.junit.jupiter.api.Assumptions", &["assumeFalse", "assumeTrue", "assumingThat"]),
    ("org.junit.jupiter.api.DynamicTest", &["dynamicTest"]),
    (
        "org.mockito.ArgumentMatchers",
        &[
            "any", "anyBoolean", "anyCollection", "anyInt", "anyList", "anyLong", "anyMap", "anySet", "anyString",
            "argThat", "eq", "isNull", "notNull",
        ],
    ),
    ("org.mockito.BDDMockito", &["then", "willAnswer", "willDoNothing", "willReturn", "willThrow"]),
    (
        "org.mockito.Mockito",
        &[
            "atLeast", "atLeastOnce", "atMost", "clearInvocations", "doCallRealMethod", "inOrder", "mockStatic", "only",
            "reset", "timeout",
        ],
    ),
    (
        "org.springframework.test.web.servlet.request.MockMvcRequestBuilders",
        &["asyncDispatch", "delete", "get", "head", "multipart", "options", "patch", "post", "put"],
    ),
    (
        "org.springframework.test.web.servlet.result.MockMvcResultMatchers",
        &[
            "content", "cookie", "flash", "forwardedUrl", "handler", "header", "jsonPath", "model", "redirectedUrl",
            "redirectedUrlPattern", "request", "status", "view", "xpath",
        ],
    ),
    ("org.springframework.test.web.servlet.result.MockMvcResultHandlers", &["log", "print"]),
    (
        "org.springframework.security.test.web.servlet.request.SecurityMockMvcRequestPostProcessors",
        &["anonymous", "csrf", "httpBasic", "jwt", "user"],
    ),
    ("org.hamcrest.MatcherAssert", &["assertThat"]),
    (
        "org.hamcrest.Matchers",
        &[
            "allOf", "any", "anyOf", "closeTo", "contains", "containsInAnyOrder", "containsString", "empty", "endsWith",
            "equalTo", "everyItem", "greaterThan", "greaterThanOrEqualTo", "hasEntry", "hasItem", "hasItems", "hasKey",
            "hasProperty", "hasSize", "instanceOf", "is", "lessThan", "lessThanOrEqualTo", "matchesPattern", "not",
            "notNullValue", "nullValue", "startsWith",
        ],
    ),
];

/// Other types recognized without an import.
pub(super) const TYPES: &[&str] = &[
    "org.springframework.data.jpa.repository.JpaRepository",
    "org.springframework.http.HttpStatus",
    "org.springframework.http.ResponseEntity",
    "org.springframework.security.config.annotation.web.builders.HttpSecurity",
    "org.springframework.security.web.SecurityFilterChain",
    "org.springframework.web.reactive.function.client.WebClient",
];

/// The first Spring Boot whose Jakarta EE packages are `jakarta.*`; they were
/// `javax.*` before.
pub(super) const FIRST_JAKARTA_BOOT: u32 = 3;

/// Widely used libraries by the packages they provide, `group:artifact`. Every
/// other library has a copy of these in it, so Maven Central's search is slow to
/// tell them apart, or gives up.
pub(super) const WIDELY_USED: &[(&str, &str)] = &[
    ("com.google.common", "com.google.guava:guava"),
    ("com.google.gson", "com.google.code.gson:gson"),
    ("io.ktor.client", "io.ktor:ktor-client-core"),
    ("io.ktor.server", "io.ktor:ktor-server-core"),
    ("io.mockk", "io.mockk:mockk"),
    ("kotlinx.coroutines", "org.jetbrains.kotlinx:kotlinx-coroutines-core"),
    ("kotlinx.coroutines.test", "org.jetbrains.kotlinx:kotlinx-coroutines-test"),
    ("kotlinx.datetime", "org.jetbrains.kotlinx:kotlinx-datetime"),
    ("kotlinx.serialization", "org.jetbrains.kotlinx:kotlinx-serialization-core"),
    ("kotlinx.serialization.json", "org.jetbrains.kotlinx:kotlinx-serialization-json"),
    ("okhttp3", "com.squareup.okhttp3:okhttp"),
    ("org.apache.commons.collections4", "org.apache.commons:commons-collections4"),
    ("org.apache.commons.csv", "org.apache.commons:commons-csv"),
    ("org.apache.commons.io", "commons-io:commons-io"),
    ("org.apache.commons.lang3", "org.apache.commons:commons-lang3"),
    ("org.apache.poi", "org.apache.poi:poi"),
    ("org.apache.poi.xssf", "org.apache.poi:poi-ooxml"),
    ("org.flywaydb.core", "org.flywaydb:flyway-core"),
    ("org.slf4j", "org.slf4j:slf4j-api"),
    ("reactor.core", "io.projectreactor:reactor-core"),
    ("retrofit2", "com.squareup.retrofit2:retrofit"),
];
