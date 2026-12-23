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
}

/// A field or a method.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Member {
    pub name: String,
    pub access: u16,
    /// Its generic signature when it has one, else its descriptor.
    pub signature: String,
}

pub(crate) const PUBLIC: u16 = 0x0001;
pub(crate) const PROTECTED: u16 = 0x0004;
pub(crate) const STATIC: u16 = 0x0008;
pub(crate) const FINAL: u16 = 0x0010;
/// Of a method; a field's is `volatile`'s.
pub(crate) const VARARGS: u16 = 0x0080;
pub(crate) const INTERFACE: u16 = 0x0200;
pub(crate) const ANNOTATION: u16 = 0x2000;
pub(crate) const ENUM: u16 = 0x4000;
/// Made by the compiler, for no one to call.
pub(crate) const SYNTHETIC: u16 = 0x1000;

const MAGIC: u32 = 0xCAFE_BABE;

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
    let (mut signature, mut nested) = (None, Vec::new());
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
            _ => {}
        }
    }
    Some(ClassFile { name, access, signature, supertypes, fields, methods, nested })
}

fn members<'a>(reader: &mut Reader<'a>, constants: &Constants<'a>) -> Option<Vec<Member>> {
    let count = reader.u16()?;
    let mut members = Vec::with_capacity(count.into());
    for _ in 0..count {
        let access = reader.u16()?;
        let name = constants.text(reader.u16()?)?.to_string();
        let mut signature = constants.text(reader.u16()?)?;
        for _ in 0..reader.u16()? {
            let (attribute, mut content) = attribute(reader, constants)?;
            if attribute == "Signature" {
                signature = constants.text(content.u16()?)?;
            }
        }
        members.push(Member { name, access, signature: signature.to_string() });
    }
    Some(members)
}

/// The next attribute's name and content.
fn attribute<'a>(reader: &mut Reader<'a>, constants: &Constants<'a>) -> Option<(&'a str, Reader<'a>)> {
    let name = reader.u16()?;
    let length = reader.u32()?;
    let content = reader.take(length.try_into().ok()?)?;
    Some((constants.text(name).unwrap_or_default(), Reader { bytes: content, at: 0 }))
}

/// The two kinds of constants that are read, by their index.
enum Constant<'a> {
    Text(&'a [u8]),
    /// Where its name is.
    Class(u16),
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
                3 | 4 | 9 | 10 | 11 | 12 | 17 | 18 => reader.other(4)?,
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
