//! The types in a class file's signatures (`Ljava/util/List<TE;>;`), as Java
//! writes them: `java.util.List<E>`, with what the type parameters stand for
//! put in place of them.

/// What type parameters stand for: each name with a type as Java writes it.
pub(crate) type TypeArguments = Vec<(String, String)>;

pub(crate) const OBJECT: &str = "java.lang.Object";

/// A class's signature: `<E:Ljava/lang/Object;>Ljava/util/AbstractList<TE;>;`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ClassSignature {
    /// Each with its bound.
    pub parameters: TypeArguments,
    pub supertypes: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct MethodType {
    /// The method's own type parameters, each with its bound.
    pub parameters: TypeArguments,
    pub arguments: Vec<String>,
    pub returns: String,
}

pub(crate) fn class_signature(signature: &str, known: &TypeArguments) -> Option<ClassSignature> {
    let mut reader = Reader { rest: signature, known };
    let parameters = reader.type_parameters()?;
    let mut supertypes = Vec::new();
    while !reader.rest.is_empty() {
        supertypes.push(reader.type_()?);
    }
    Some(ClassSignature { parameters, supertypes })
}

pub(crate) fn method_type(signature: &str, known: &TypeArguments) -> Option<MethodType> {
    let mut reader = Reader { rest: signature, known };
    let parameters = reader.type_parameters()?;
    // Its own hide the class's of the same name.
    let known: TypeArguments =
        known.iter().filter(|(name, _)| !parameters.iter().any(|(own, _)| own == name)).cloned().collect();
    reader.known = &known;
    reader.expect('(')?;
    let mut arguments = Vec::new();
    while !reader.takes(')') {
        arguments.push(reader.type_()?);
    }
    Some(MethodType { returns: reader.type_()?, parameters, arguments })
}

pub(crate) fn field_type(signature: &str, known: &TypeArguments) -> Option<String> {
    Reader { rest: signature, known }.type_()
}

struct Reader<'a> {
    rest: &'a str,
    known: &'a TypeArguments,
}

impl<'a> Reader<'a> {
    fn takes(&mut self, c: char) -> bool {
        let rest = self.rest.strip_prefix(c);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    fn expect(&mut self, c: char) -> Option<()> {
        self.takes(c).then_some(())
    }

    fn until(&mut self, is_end: impl Fn(char) -> bool) -> Option<&'a str> {
        let (taken, rest) = self.rest.split_at(self.rest.find(is_end)?);
        self.rest = rest;
        Some(taken)
    }

    /// `<K:Ljava/lang/Object;V::Ljava/lang/Comparable<TK;>;>`
    fn type_parameters(&mut self) -> Option<TypeArguments> {
        let mut parameters = Vec::new();
        if !self.takes('<') {
            return Some(parameters);
        }
        while !self.takes('>') {
            let name = self.until(|c| c == ':')?.to_string();
            let mut bound = None;
            while self.takes(':') {
                // No class before the interfaces.
                if !self.rest.starts_with(':') {
                    let found = self.type_()?;
                    bound.get_or_insert(found);
                }
            }
            parameters.push((name, bound.unwrap_or_else(|| OBJECT.to_string())));
        }
        Some(parameters)
    }

    fn type_(&mut self) -> Option<String> {
        let kind = self.rest.chars().next()?;
        self.rest = &self.rest[kind.len_utf8()..];
        let primitive = match kind {
            'B' => "byte",
            'C' => "char",
            'D' => "double",
            'F' => "float",
            'I' => "int",
            'J' => "long",
            'S' => "short",
            'V' => "void",
            'Z' => "boolean",
            '[' => return Some(self.type_()? + "[]"),
            'T' => {
                let name = self.until(|c| c == ';')?;
                self.expect(';')?;
                let known = self.known.iter().find(|(known, _)| known == name);
                return Some(known.map_or_else(|| name.to_string(), |(_, stands_for)| stands_for.clone()));
            }
            'L' => return self.class(),
            _ => return None,
        };
        Some(primitive.to_string())
    }

    /// `java/util/Map$Entry<TK;TV;>;`, and `Outer<TT;>.Inner;`.
    fn class(&mut self) -> Option<String> {
        let mut written = String::new();
        loop {
            written += &dotted(self.until(|c| matches!(c, '<' | ';' | '.'))?);
            if self.takes('<') {
                let arguments = self.type_arguments()?;
                // Those of a type around are left out: Java's names have
                // arguments at their end alone.
                if self.rest.starts_with(';') {
                    written += &format!("<{}>", arguments.join(", "));
                }
            }
            if self.takes(';') {
                return Some(written);
            }
            self.expect('.')?;
            written.push('.');
        }
    }

    fn type_arguments(&mut self) -> Option<Vec<String>> {
        let mut arguments = Vec::new();
        while !self.takes('>') {
            arguments.push(if self.takes('*') {
                "?".to_string()
            } else if self.takes('+') {
                wildcard("? extends ", self.type_()?)
            } else if self.takes('-') {
                wildcard("? super ", self.type_()?)
            } else {
                self.type_()?
            });
        }
        Some(arguments)
    }
}

/// A type parameter may stand for a wildcard already.
fn wildcard(bound: &str, written: String) -> String {
    if written.starts_with('?') { written } else { format!("{bound}{written}") }
}

/// `java.util.Map.Entry` for `java/util/Map$Entry`.
pub(crate) fn dotted(class_name: &str) -> String {
    class_name.replace(['/', '$'], ".")
}

/// `written` with every type in it left without its package:
/// `Map.Entry<String, Order>`.
pub(crate) fn without_packages(written: &str) -> String {
    let mut short = String::with_capacity(written.len());
    let mut rest = written;
    while let Some(c) = rest.chars().next() {
        let end = rest.find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$' | '.'))).unwrap_or(rest.len());
        if end == 0 {
            short.push(c);
            rest = &rest[c.len_utf8()..];
        } else {
            short += &crate::type_names::type_path(&rest[..end]);
            rest = &rest[end..];
        }
    }
    short
}

/// Finds in `pattern`, which names some of `parameters`, what each of these is
/// in `written`: `R` of `Stream<? extends R>` in `Stream<Order>`.
pub(crate) fn match_parameters(pattern: &str, written: &str, parameters: &TypeArguments, found: &mut TypeArguments) {
    use crate::library_types::{name_and_arguments, without_wildcard};

    let (pattern, written) = (without_wildcard(pattern), without_wildcard(written));
    if written == "?" || written.is_empty() {
        return;
    }
    if parameters.iter().any(|(name, _)| name == pattern) {
        if !found.iter().any(|(name, _)| name == pattern) {
            found.push((pattern.to_string(), written.to_string()));
        }
        return;
    }
    if let (Some((_, patterns)), Some((_, written))) = (name_and_arguments(pattern), name_and_arguments(written)) {
        for (pattern, written) in patterns.into_iter().zip(written) {
            match_parameters(pattern, written, parameters, found);
        }
    }
}

#[cfg(test)]
#[path = "type_signature_test.rs"]
mod type_signature_test;
