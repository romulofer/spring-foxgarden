use super::*;

/// The names, those in the body of a type after a `+`.
fn told(language_id: &str, source: &str) -> String {
    let mut parser = tree_sitter::Parser::new();
    let grammar = if language_id == JAVA { tree_sitter_java::LANGUAGE } else { crate::kotlin_grammar::LANGUAGE };
    parser.set_language(&grammar.into()).unwrap();
    let tree = parser.parse(source, None).unwrap();
    let names = types_in_use(language_id, &tree, source).into_iter();
    names.map(|used| format!("{}{}", if used.is_in_a_body { "+" } else { "" }, &source[used.range])).collect::<Vec<_>>().join(" ")
}

#[test]
fn a_java_files_types_are_told_where_they_are_used() {
    for (source, expected) in [
        ("package Aa.Bb;\nimport Cc.Dd;\n@Ee class Ff<Gg extends Hh> extends Ii<Jj> implements Kk.Ll { }", "Ee Hh Ii Jj Kk"),
        ("class Aa { Bb<Cc[]> b; @Dd(Ee.Ff) Gg g(Hh h) throws Ii { return Jj.k(l.Mm, Nn::o); } }", "+Bb +Cc +Dd +Ee +Gg +Hh +Ii +Jj +Nn"),
        ("class Aa { void b() { Cc.Dd.e(); new Ff<>(); var g = (Hh) i; if (j instanceof Kk k) { } int l = Mm.Nn; } }", "+Cc +Ff +Hh +Kk +Mm"),
        // Declared here, wherever that is.
        ("class Aa { Bb b; <Cc> Cc c(Cc Dd) { Dd.e(); return null; } enum Ee { Ff } Ee e = Ee.Ff; static class Bb { } String Gg; void g() { Gg.h(); } }", "+String"),
        ("class Aa { Bb b = new Cc() { Dd d; }; Ee e = Ff -> Ff.g(); // Hh\n String s = \"I\"; }", "+Bb +Cc +Ee +String"),
        ("class Aa { java.util.List<Bb> b; void c() { java.util.Dd.e(); f.Gg.h(); Ii(); } }", "+Bb"),
        ("class Aa { void b() { Cc. } }", ""),
        ("class Aa { int b = R.id.c; }", ""),
        ("@Aa.Bb record Cc(Dd d) { }", "Aa Dd"),
    ] {
        assert_eq!(told(JAVA, source), expected, "{source}");
    }
}

#[test]
fn a_kotlin_files_types_are_told_where_they_are_used() {
    for (source, expected) in [
        ("package a.Bb\nimport c.Dd\nimport c.Ee as Ff\n@Gg class Hh<Ii : Jj>(val k: Kk) : Ll<Mm>(Nn()), Oo by Pp.q", "Gg Jj Kk Ll Mm Nn Oo Pp"),
        ("fun a(b: Bb?): Cc<Dd> = Ee(Ff.Gg, Hh::i, Jj::class)", "Bb Cc Dd Ee Ff Hh Jj"),
        ("class Aa { val b: Bb = Cc { Dd.e }\n fun Ff.g(h: (Hh) -> Ii) { j as? Jj; k is Kk; Ll.Mm.n() } }", "+Bb +Cc +Dd +Ff +Hh +Ii +Jj +Kk +Ll"),
        ("enum class Aa { Bb, Cc }\nobject Dd { val Ee = 1; fun Ff() = Aa.Bb }\ntypealias Gg = Hh\nval i = Dd.Ee + Ff() + Ee.toInt()", "Hh"),
        ("val a = object : Bb() { val c: Cc }\nval d = \"D ${Ee.f} $Gg\" // Hh", "Ee"),
        ("val a: java.util.List<Bb> = java.util.Cc.d()\nval e = f.Gg()", "Bb"),
    ] {
        assert_eq!(told(KOTLIN, source), expected, "{source}");
    }
    // What `this` is in a lambda may have a function of the name.
    assert_eq!(told(KOTLIN, "val a = URL(b)\nval c = d { IF(it) { SET(FF.g) }; Hh() }"), "URL FF Hh");
    assert_eq!(told("python", "class Aa { Bb b; }"), "");
}
