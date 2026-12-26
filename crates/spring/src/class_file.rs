//! What a compiled class declares, read from its `.class` file: names, access
//! flags and signatures. The code and everything else in it is passed over.

/// One `.class` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClassFile {
    /// As the file writes it: `java/util/Map$Entry`.
    pub name: String,
    pub access: u16,
    /// Its type parameters and supertypes. One without generics has none: they
    /// are in `supertypes` then.
    pub signature: Option<String>,
    /// The superclass, then the interfaces, by the names their files have.
    pub supertypes: Vec<String>,
    pub fields: Vec<Member>,
    pub methods: Vec<Member>,
    /// The types declared in its body: the simple name and access flags.
    pub nested: Vec<(String, u16)>,
    /// Whether Kotlin's compiler made it, which tells more of it
    /// (`parse_kotlin`).
    pub is_kotlins: bool,
    /// Whether it is an interface that a function is meant to stand for: one
    /// annotated with `@FunctionalInterface`.
    pub is_function: bool,
}

impl ClassFile {
    /// Whether the file leaves out what one of its methods calls the values it
    /// takes.
    pub fn lacks_names(&self) -> bool {
        self.methods.iter().any(|method| method.access & SYNTHETIC == 0 && method.parameters.is_empty() && !method.signature.contains("()"))
    }
}

/// A field or a method.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Member {
    pub name: String,
    pub access: u16,
    /// Its generic signature when it has one, else its descriptor.
    pub signature: String,
    /// The names of what a method takes, when the file tells them all: the
    /// compiler keeps them with `-parameters`, or for a debugger.
    pub parameters: Vec<String>,
}

pub(crate) const PUBLIC: u16 = 0x0001;
pub(crate) const PROTECTED: u16 = 0x0004;
pub(crate) const STATIC: u16 = 0x0008;
pub(crate) const FINAL: u16 = 0x0010;
/// Of a method; a field's is `volatile`'s.
pub(crate) const VARARGS: u16 = 0x0080;
pub(crate) const INTERFACE: u16 = 0x0200;
pub(crate) const ABSTRACT: u16 = 0x0400;
pub(crate) const ANNOTATION: u16 = 0x2000;
pub(crate) const ENUM: u16 = 0x4000;
/// Made by the compiler, for no one to call.
pub(crate) const SYNTHETIC: u16 = 0x1000;

const MAGIC: u32 = 0xCAFE_BABE;

/// The access flags of a class file, by itself far less work than `parse`.
pub(crate) fn access(bytes: &[u8]) -> Option<u16> {
    let mut reader = Reader { bytes, at: 0 };
    if reader.u32()? != MAGIC {
        return None;
    }
    reader.skip(4)?;
    Constants::read(&mut reader)?;
    reader.u16()
}

/// `None` for anything that is no class file, or one cut short.
pub(crate) fn parse(bytes: &[u8]) -> Option<ClassFile> {
    let mut reader = Reader { bytes, at: 0 };
    if reader.u32()? != MAGIC {
        return None;
    }
    reader.skip(4)?;
    let constants = Constants::read(&mut reader)?;
    let access = reader.u16()?;
    let name = constants.class_name(reader.u16()?)?;
    let mut supertypes: Vec<String> = constants.class_name(reader.u16()?).into_iter().collect();
    for _ in 0..reader.u16()? {
        supertypes.push(constants.class_name(reader.u16()?)?);
    }
    let fields = members(&mut reader, &constants)?;
    let methods = members(&mut reader, &constants)?;
    let (mut signature, mut nested, mut is_kotlins, mut is_function) = (None, Vec::new(), false, false);
    for _ in 0..reader.u16()? {
        let (attribute, mut content) = attribute(&mut reader, &constants)?;
        match attribute {
            "Signature" => signature = Some(constants.text(content.u16()?)?.to_string()),
            "InnerClasses" => {
                for _ in 0..content.u16()? {
                    let (inner, _outer, simple, access) = (content.u16()?, content.u16()?, content.u16()?, content.u16()?);
                    // Lists every nested type the file mentions, not only its
                    // own. One without a name is anonymous.
                    let (Some(inner), Some(simple)) = (constants.class_name(inner), constants.text(simple)) else { continue };
                    if inner.strip_suffix(simple).and_then(|outer| outer.strip_suffix('$')) == Some(&name) {
                        nested.push((simple.to_string(), access));
                    }
                }
            }
            "RuntimeVisibleAnnotations" => {
                let has = |annotation: &str| {
                    constants.0.iter().any(|constant| matches!(constant, Constant::Text(text) if *text == annotation.as_bytes()))
                };
                (is_kotlins, is_function) = (has(METADATA), has(FUNCTIONAL_INTERFACE));
            }
            _ => {}
        }
    }
    Some(ClassFile { name, access, signature, supertypes, fields, methods, nested, is_kotlins, is_function })
}

/// The annotation of the classes Kotlin's compiler makes.
const METADATA: &str = "Lkotlin/Metadata;";
const FUNCTIONAL_INTERFACE: &str = "Ljava/lang/FunctionalInterface;";

/// What Kotlin's compiler tells of a class it made.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct KotlinFile {
    /// Whether it is one the source declares, rather than one that holds what a
    /// file declares outside of any.
    pub is_class: bool,
    pub package: String,
    /// `d1` and `d2` of its `@Metadata`.
    pub data: Vec<u8>,
    pub strings: Vec<String>,
    /// The methods that are deprecated, by name and descriptor, and whether
    /// source code can still call them.
    pub deprecated: Vec<(String, String, bool)>,
}

/// `None` for any other class.
pub(crate) fn parse_kotlin(bytes: &[u8]) -> Option<KotlinFile> {
    let mut reader = Reader { bytes, at: 0 };
    if reader.u32()? != MAGIC {
        return None;
    }
    reader.skip(4)?;
    let constants = Constants::read(&mut reader)?;
    reader.skip(2)?;
    let name = constants.class_name(reader.u16()?)?;
    reader.skip(2)?;
    let interfaces = reader.u16()?;
    reader.skip(2 * usize::from(interfaces))?;
    let mut deprecated = Vec::new();
    for is_method in [false, true] {
        for _ in 0..reader.u16()? {
            let access = reader.u16()?;
            let (name, descriptor) = (constants.text(reader.u16()?)?, constants.text(reader.u16()?)?);
            let mut is_deprecated = false;
            for _ in 0..reader.u16()? {
                is_deprecated |= attribute(&mut reader, &constants)?.0 == "Deprecated";
            }
            // One with `reified` types is synthetic too, without being
            // deprecated.
            if is_method && is_deprecated {
                deprecated.push((name.to_string(), descriptor.to_string(), access & SYNTHETIC == 0));
            }
        }
    }
    for _ in 0..reader.u16()? {
        let (attribute, mut content) = attribute(&mut reader, &constants)?;
        if attribute != "RuntimeVisibleAnnotations" {
            continue;
        }
        for _ in 0..content.u16()? {
            let type_ = constants.text(content.u16()?)?;
            let mut values = Vec::new();
            for _ in 0..content.u16()? {
                values.push((constants.text(content.u16()?)?, annotation_value(&mut content, &constants, 0)?));
            }
            if type_ != METADATA {
                continue;
            }
            let mut value = |name: &str| {
                let at = values.iter().position(|(known, _)| *known == name)?;
                Some(values.swap_remove(at).1)
            };
            let is_class = match value("k")?[..] {
                [AnnotationValue::Number(1)] => true,
                // A file, or a part of one of several with the same name.
                [AnnotationValue::Number(2 | 5)] => false,
                _ => return None,
            };
            let texts = |values: Vec<AnnotationValue>| {
                let text = |value| if let AnnotationValue::Text(text) = value { unmodified(text) } else { String::new() };
                values.into_iter().map(text).collect::<Vec<String>>()
            };
            let mut data = texts(value("d1")?).concat().chars().map(|c| c as u8).collect::<Vec<u8>>();
            // Marks that each character is a byte, as they are since Kotlin 1.4.
            if data.first() != Some(&0) {
                return None;
            }
            data.remove(0);
            let package = value("pn").map(|package| texts(package).concat()).filter(|package| !package.is_empty());
            let package = package.unwrap_or_else(|| dotted_package(&name));
            return Some(KotlinFile { is_class, package, data, strings: texts(value("d2")?), deprecated });
        }
    }
    None
}

fn dotted_package(class_name: &str) -> String {
    class_name.rsplit_once('/').map_or(String::new(), |(package, _)| package.replace('/', "."))
}

/// A value in an annotation, those of an array one by one.
enum AnnotationValue<'a> {
    Number(u32),
    Text(&'a [u8]),
    Other,
}

const MAX_ANNOTATION_DEPTH: usize = 8;

fn annotation_value<'a>(content: &mut Reader<'a>, constants: &Constants<'a>, depth: usize) -> Option<Vec<AnnotationValue<'a>>> {
    let value = match content.u8()? {
        _ if depth > MAX_ANNOTATION_DEPTH => return None,
        b'[' => {
            let mut values = Vec::new();
            for _ in 0..content.u16()? {
                values.extend(annotation_value(content, constants, depth + 1)?);
            }
            return Some(values);
        }
        b'@' => {
            content.skip(2)?;
            for _ in 0..content.u16()? {
                content.skip(2)?;
                annotation_value(content, constants, depth + 1)?;
            }
            AnnotationValue::Other
        }
        b'e' => {
            content.skip(4)?;
            AnnotationValue::Other
        }
        _ => match constants.0.get(usize::from(content.u16()?))? {
            Constant::Text(text) => AnnotationValue::Text(text),
            Constant::Number(number) => AnnotationValue::Number(*number),
            _ => AnnotationValue::Other,
        },
    };
    Some(vec![value])
}

/// The text a class file keeps in `bytes`: a zero as two of them, and a
/// character beyond 16 bits as two of three.
fn unmodified(bytes: &[u8]) -> String {
    let mut units = Vec::with_capacity(bytes.len());
    let mut bytes = bytes.iter().map(|byte| u16::from(*byte));
    let rest = |bytes: &mut dyn Iterator<Item = u16>| bytes.next().unwrap_or_default() & 0x3f;
    while let Some(first) = bytes.next() {
        units.push(match first {
            0..=0x7f => first,
            0x80..=0xdf => (first & 0x1f) << 6 | rest(&mut bytes),
            _ => (first & 0xf) << 12 | rest(&mut bytes) << 6 | rest(&mut bytes),
        });
    }
    String::from_utf16_lossy(&units)
}

fn members<'a>(reader: &mut Reader<'a>, constants: &Constants<'a>) -> Option<Vec<Member>> {
    let count = reader.u16()?;
    let mut members = Vec::with_capacity(count.into());
    for _ in 0..count {
        let access = reader.u16()?;
        let name = constants.text(reader.u16()?)?.to_string();
        let descriptor = constants.text(reader.u16()?)?;
        let mut signature = descriptor;
        let mut parameters = Vec::new();
        for _ in 0..reader.u16()? {
            let (attribute, mut content) = attribute(reader, constants)?;
            match attribute {
                "Signature" => signature = constants.text(content.u16()?)?,
                "MethodParameters" => parameters = named_parameters(&mut content, constants).unwrap_or_default(),
                "Code" if parameters.is_empty() => {
                    parameters = parameters_of_code(&mut content, constants, descriptor, access & STATIC != 0).unwrap_or_default();
                }
                _ => {}
            }
        }
        members.push(Member { name, access, signature: signature.to_string(), parameters });
    }
    Some(members)
}

/// Those the source does not write: an enum constant's name and number, or the
/// value an inner class is in.
const MANDATED: u16 = 0x8000;

fn named_parameters(content: &mut Reader, constants: &Constants) -> Option<Vec<String>> {
    let mut names = Vec::new();
    for _ in 0..content.u8()? {
        let (name, access) = (content.u16()?, content.u16()?);
        if access & (SYNTHETIC | MANDATED) == 0 {
            names.push(constants.text(name)?.to_string());
        }
    }
    Some(names)
}

/// The names a debugger shows for what a method with this `descriptor` takes.
fn parameters_of_code<'a>(content: &mut Reader<'a>, constants: &Constants<'a>, descriptor: &str, is_static: bool) -> Option<Vec<String>> {
    let places = places_of_parameters(descriptor, u16::from(!is_static));
    if places.is_empty() {
        return None;
    }
    content.skip(4)?;
    let code = content.u32()?;
    content.skip(code.try_into().ok()?)?;
    let handlers = content.u16()?;
    content.skip(8 * usize::from(handlers))?;
    for _ in 0..content.u16()? {
        let (attribute, mut variables) = attribute(content, constants)?;
        if attribute != "LocalVariableTable" {
            continue;
        }
        let mut names = vec![None; places.len()];
        for _ in 0..variables.u16()? {
            let start = variables.u16()?;
            variables.skip(2)?;
            let name = variables.u16()?;
            variables.skip(2)?;
            let place = variables.u16()?;
            // A variable of a block may take the place of one that is over.
            if start == 0 && let Some(at) = places.iter().position(|known| *known == place) {
                names[at] = constants.text(name).map(str::to_string);
            }
        }
        return names.into_iter().collect();
    }
    None
}

/// Where a method keeps each value it takes, the first in `first`: a long or a
/// double takes two places.
fn places_of_parameters(descriptor: &str, first: u16) -> Vec<u16> {
    let mut places = Vec::new();
    let mut next = first;
    let mut letters = descriptor.trim_start_matches('(').chars();
    let mut is_array = false;
    while let Some(letter) = letters.next().filter(|letter| *letter != ')') {
        if letter == '[' {
            is_array = true;
            continue;
        }
        if letter == 'L' {
            letters.by_ref().find(|letter| *letter == ';');
        }
        places.push(next);
        next += if !is_array && matches!(letter, 'J' | 'D') { 2 } else { 1 };
        is_array = false;
    }
    places
}

/// The next attribute's name and content.
fn attribute<'a>(reader: &mut Reader<'a>, constants: &Constants<'a>) -> Option<(&'a str, Reader<'a>)> {
    let name = reader.u16()?;
    let length = reader.u32()?;
    let content = reader.take(length.try_into().ok()?)?;
    Some((constants.text(name).unwrap_or_default(), Reader { bytes: content, at: 0 }))
}

/// The kinds of constants that are read, by their index.
enum Constant<'a> {
    Text(&'a [u8]),
    /// Where its name is.
    Class(u16),
    Number(u32),
    Other,
}

struct Constants<'a>(Vec<Constant<'a>>);

impl<'a> Constants<'a> {
    fn read(reader: &mut Reader<'a>) -> Option<Self> {
        let count = usize::from(reader.u16()?);
        // The first index is 1.
        let mut constants = vec![Constant::Other];
        while constants.len() < count {
            let constant = match reader.u8()? {
                1 => {
                    let length = reader.u16()?;
                    Constant::Text(reader.take(length.into())?)
                }
                7 => Constant::Class(reader.u16()?),
                8 | 16 | 19 | 20 => reader.other(2)?,
                15 => reader.other(3)?,
                3 => Constant::Number(reader.u32()?),
                4 | 9 | 10 | 11 | 12 | 17 | 18 => reader.other(4)?,
                // A long or a double takes two places.
                5 | 6 => {
                    constants.push(Constant::Other);
                    reader.other(8)?
                }
                _ => return None,
            };
            constants.push(constant);
        }
        Some(Self(constants))
    }

    fn text(&self, index: u16) -> Option<&'a str> {
        match self.0.get(usize::from(index))? {
            Constant::Text(bytes) => std::str::from_utf8(bytes).ok(),
            _ => None,
        }
    }

    fn class_name(&self, index: u16) -> Option<String> {
        match self.0.get(usize::from(index))? {
            Constant::Class(name) => self.text(*name).map(str::to_string),
            _ => None,
        }
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, length: usize) -> Option<&'a [u8]> {
        let taken = self.bytes.get(self.at..self.at.checked_add(length)?)?;
        self.at += length;
        Some(taken)
    }

    fn skip(&mut self, length: usize) -> Option<()> {
        self.take(length).map(|_| ())
    }

    fn other(&mut self, length: usize) -> Option<Constant<'a>> {
        self.skip(length).map(|()| Constant::Other)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|bytes| bytes[0])
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_be_bytes(self.take(2)?.try_into().ok()?))
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes(self.take(4)?.try_into().ok()?))
    }
}

#[cfg(test)]
#[path = "class_file_test.rs"]
mod class_file_test;
