use super::*;
use crate::test_classes::class;

const ENTRY: &str = "interface java/util/Map$Entry <K:Ljava/lang/Object;>Ljava/lang/Object;
    MAX I
    getKey ()TK;
    static synthetic lambda$of ()V
    type Kind";

#[test]
fn a_class_file_tells_its_name_members_and_nested_types() {
    let found = parse(&class(ENTRY)).unwrap();

    assert_eq!(found.name, "java/util/Map$Entry");
    assert_eq!(found.access, PUBLIC | INTERFACE);
    assert_eq!(found.signature.as_deref(), Some("<K:Ljava/lang/Object;>Ljava/lang/Object;"));
    assert_eq!(found.supertypes, ["java/lang/Object"]);
    let member = |name: &str, access, signature: &str| Member { name: name.to_string(), access, signature: signature.to_string(), parameters: Vec::new() };
    assert_eq!(found.fields, [member("MAX", PUBLIC, "I")]);
    assert_eq!(found.methods, [member("getKey", PUBLIC, "()TK;"), member("lambda$of", PUBLIC | STATIC | SYNTHETIC, "()V")]);
    assert_eq!(found.nested, [("Kind".to_string(), PUBLIC | STATIC)]);
}

#[test]
fn a_methods_parameters_have_the_names_the_file_keeps() {
    let places = |descriptor: &str, first| places_of_parameters(descriptor, first);
    assert_eq!(places("(JLjava/lang/String;[J[[DDI)V", 1), [1, 3, 4, 5, 6, 8]);
    assert_eq!(places("()J", 0), Vec::<u16>::new());

    let found = parse(&class(
        "shop/Shop
        open(id,name) (JLjava/lang/String;)V
        static put(count,all) (I[J)V
        close(name) (Ljava/lang/String;Z)V",
    ));
    let names: Vec<Vec<String>> = found.unwrap().methods.into_iter().map(|method| method.parameters).collect();
    assert_eq!(names, [vec!["id", "name"], vec!["count", "all"], vec!["name"]]);
}

#[test]
fn a_file_cut_short_or_of_another_kind_is_none() {
    let whole = class(ENTRY);
    for length in 0..whole.len() {
        assert_eq!(parse(&whole[..length]), None, "{length} bytes");
    }
    assert_eq!(parse(b"PK\x03\x04 and more that is no class"), None);
}
