//! `lib/modules`, where a JDK from 9 on keeps its own classes: an index by
//! name, then the files, none of them compressed as JDKs are shipped, but maybe
//! as `jlink` makes one. Only what one class takes is read of its 140 MB.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Mutex;

use flate2::read::ZlibDecoder;

use crate::class_names::is_offered;

const MAGIC: u32 = 0xCAFE_DADA;
const HEADER_SIZE: u64 = 28;
pub(crate) const HASH_MULTIPLIER: i32 = 0x0100_0193;
/// Far above any class. A length read from a broken file is not trusted.
const MAX_SIZE: u64 = 16 << 20;

const COMPRESSED_MAGIC: u32 = 0xCAFE_FAFA;
const COMPRESSED_HEADER_SIZE: usize = 29;
/// In how many ways, one after another, a file may be compressed.
const MAX_WAYS: usize = 3;

pub(crate) struct JImage {
    file: Mutex<File>,
    /// How many names the index has room for.
    slots: u32,
    /// Where each part of the file starts.
    offsets: u64,
    locations: u64,
    strings: u64,
    contents: u64,
}

/// Where a file of the image is, by the kind each number has in the index.
type Location = [u64; 8];

const MODULE: usize = 1;
const PARENT: usize = 2;
const BASE: usize = 3;
const EXTENSION: usize = 4;
const OFFSET: usize = 5;
const COMPRESSED: usize = 6;
const SIZE: usize = 7;

impl JImage {
    pub fn open(path: &Path) -> Option<Self> {
        let mut file = File::open(path).ok()?;
        let header = numbers(&read_at(&mut file, 0, HEADER_SIZE)?);
        let [magic, _version, _flags, _files, slots, locations_size, strings_size] = header[..] else {
            return None;
        };
        // Written in the byte order of the machine it is for.
        if magic != MAGIC || slots == 0 {
            return None;
        }
        let offsets = HEADER_SIZE + u64::from(slots) * 4;
        let locations = offsets + u64::from(slots) * 4;
        let strings = locations + u64::from(locations_size);
        Some(Self { file: Mutex::new(file), slots, offsets, locations, strings, contents: strings + u64::from(strings_size) })
    }

    /// The class file of `class_name`, `java/util/Map$Entry`.
    pub fn class(&self, class_name: &str) -> Option<Vec<u8>> {
        let mut file = self.file.lock().ok()?;
        let (package, _) = class_name.rsplit_once('/')?;
        let modules = self.contents_of(&mut file, &format!("/packages/{}", package.replace('/', ".")))?;
        // Each module that has the package, whether it is empty there, and its
        // name.
        numbers(&modules).as_chunks().0.iter().find_map(|[_is_empty, name]| {
            let module = self.string(&mut file, (*name).into())?;
            self.contents_of(&mut file, &format!("/{module}/{class_name}.class"))
        })
    }

    /// The names of the classes a file may import. Reads the whole index, some
    /// 3 MB.
    pub fn names(&self) -> Vec<String> {
        self.read_names().unwrap_or_default()
    }

    fn read_names(&self) -> Option<Vec<String>> {
        let mut file = self.file.lock().ok()?;
        let mut offsets = numbers(&read_at(&mut file, self.offsets, u64::from(self.slots) * 4)?);
        // A slot without a file has that of another.
        offsets.sort_unstable();
        offsets.dedup();
        let locations = read_at(&mut file, self.locations, self.strings - self.locations)?;
        let strings = read_at(&mut file, self.strings, self.contents - self.strings)?;
        let string = |at: u64| {
            let rest = strings.get(usize::try_from(at).ok()?..)?;
            std::str::from_utf8(&rest[..rest.iter().position(|byte| *byte == 0)?]).ok()
        };
        let name = |offset: u32| {
            let location = location(locations.get(offset as usize..)?)?;
            let is_class = string(location[EXTENSION])? == "class";
            is_class.then(|| Some(format!("{}/{}", string(location[PARENT])?, string(location[BASE])?)))?
        };
        Some(offsets.into_iter().filter_map(name).filter(|name| is_offered(name)).collect())
    }

    fn contents_of(&self, file: &mut File, name: &str) -> Option<Vec<u8>> {
        let location = self.locate(file, name)?;
        let at = self.contents.checked_add(location[OFFSET])?;
        if location[COMPRESSED] == 0 {
            return read_at(file, at, location[SIZE]);
        }
        let mut content = read_at(file, at, location[COMPRESSED])?;
        // It may be compressed in one way and then in another.
        for _ in 0..MAX_WAYS {
            let Some(header) = CompressedHeader::of(&content) else { break };
            let compressed = content.get(COMPRESSED_HEADER_SIZE..)?.get(..usize::try_from(header.size).ok()?)?;
            content = match self.string(file, header.way)?.as_str() {
                "zip" => {
                    let mut whole = Vec::new();
                    ZlibDecoder::new(compressed).take(MAX_SIZE).read_to_end(&mut whole).ok()?;
                    whole
                }
                "compact-cp" => with_strings(compressed, |offset| self.string_bytes(file, offset))?,
                _ => return None,
            };
            if content.len() as u64 != header.whole_size {
                return None;
            }
        }
        Some(content)
    }

    fn locate(&self, file: &mut File, name: &str) -> Option<Location> {
        let slot = |seed: i32| u64::from(hash(name, seed) as u32 % self.slots);
        let redirect = numbers(&read_at(file, HEADER_SIZE + slot(HASH_MULTIPLIER) * 4, 4)?)[0] as i32;
        let index = match redirect {
            0 => return None,
            1.. => slot(redirect),
            _ => u64::from((-1 - redirect) as u32),
        };
        let offset = numbers(&read_at(file, self.offsets + index * 4, 4)?)[0];
        // At most 7 numbers of 8 bytes, each after its kind.
        let location = location(&read_up_to(file, self.locations + u64::from(offset), 64)?)?;
        // Any name leads to some file.
        let mut found = String::new();
        for (part, before) in [(MODULE, "/"), (PARENT, "/"), (BASE, "/"), (EXTENSION, ".")] {
            let part = self.string(file, location[part])?;
            if !part.is_empty() {
                found = found + before + &part;
            }
        }
        (found == name).then_some(location)
    }

    fn string(&self, file: &mut File, offset: u64) -> Option<String> {
        String::from_utf8(self.string_bytes(file, offset)?).ok()
    }

    /// As a class file writes it, which is not always UTF-8.
    fn string_bytes(&self, file: &mut File, offset: u64) -> Option<Vec<u8>> {
        let at = self.strings.checked_add(offset)?;
        // Nearly all are short. A class file has none above 64 KB.
        [512, 1 << 16].into_iter().find_map(|length| {
            let mut bytes = read_up_to(file, at, length)?;
            bytes.truncate(bytes.iter().position(|byte| *byte == 0)?);
            Some(bytes)
        })
    }
}

/// What comes before a compressed file.
struct CompressedHeader {
    size: u64,
    whole_size: u64,
    /// Where the name of how it is compressed is, among the strings.
    way: u64,
}

impl CompressedHeader {
    /// `None` for one that is not compressed.
    fn of(content: &[u8]) -> Option<Self> {
        let number = |at: usize| Some(u32::from_ne_bytes(content.get(at..at + 4)?.try_into().ok()?));
        let long = |at: usize| Some(u64::from_ne_bytes(content.get(at..at + 8)?.try_into().ok()?));
        (number(0)? == COMPRESSED_MAGIC).then_some(Self { size: long(4)?, whole_size: long(12)?, way: number(20)?.into() })
    }
}

/// The class file `content` with the strings that the image keeps for all its
/// classes back in their places.
fn with_strings(content: &[u8], mut string: impl FnMut(u64) -> Option<Vec<u8>>) -> Option<Vec<u8>> {
    /// The kinds of constants: a string, those of 8 bytes, which count twice,
    /// and those that stand for a string of the image.
    const UTF8: u8 = 1;
    const LONG: u8 = 5;
    const DOUBLE: u8 = 6;
    const SHARED: u8 = 23;
    const SHARED_DESCRIPTOR: u8 = 25;

    let mut whole = content.get(..10)?.to_vec();
    let count = u16::from_be_bytes([content[8], content[9]]);
    let mut rest = &content[10..];
    let mut constant = 1;
    while constant < count {
        let (kind, after) = rest.split_first()?;
        rest = after;
        let mut add = |text: &[u8]| {
            whole.push(UTF8);
            whole.extend(u16::try_from(text.len()).ok()?.to_be_bytes());
            whole.extend(text);
            Some(())
        };
        match *kind {
            SHARED => add(&string(shared_number(&mut rest)?)?)?,
            SHARED_DESCRIPTOR => {
                let descriptor = string(shared_number(&mut rest)?)?;
                let length = usize::try_from(shared_number(&mut rest)?).ok()?;
                let (mut names, after) = rest.split_at_checked(length)?;
                rest = after;
                if names.is_empty() {
                    add(&descriptor)?;
                } else {
                    // After each `L` a package and a name are left out.
                    let mut text = Vec::new();
                    for byte in descriptor {
                        text.push(byte);
                        if byte == b'L' {
                            let package = string(shared_number(&mut names)?)?;
                            let name = string(shared_number(&mut names)?)?;
                            text.extend(&package);
                            text.extend((!package.is_empty()).then_some(b'/'));
                            text.extend(name);
                        }
                    }
                    add(&text)?;
                }
            }
            kind => {
                let size = match kind {
                    UTF8 => 2 + usize::from(u16::from_be_bytes([*rest.first()?, *rest.get(1)?])),
                    7 | 8 | 16 | 19 | 20 => 2,
                    15 => 3,
                    3 | 4 | 9..=12 | 17 | 18 => 4,
                    LONG | DOUBLE => 8,
                    _ => return None,
                };
                let (own, after) = rest.split_at_checked(size)?;
                whole.push(kind);
                whole.extend(own);
                rest = after;
                constant += u16::from(matches!(kind, LONG | DOUBLE));
            }
        }
        constant += 1;
    }
    whole.extend(rest);
    Some(whole)
}

/// Reads a number of 1 to 4 bytes: with the highest bit set, the next two say
/// how many there are, and the others start it.
fn shared_number(bytes: &mut &[u8]) -> Option<u64> {
    let first = *bytes.first()?;
    let (length, start) = if first & 0x80 == 0 { (4, first) } else { (usize::from(first >> 5 & 3), first & 0x1F) };
    let (number, rest) = bytes.split_at_checked(length.max(1))?;
    *bytes = rest;
    Some(number[1..].iter().fold(u64::from(start), |number, byte| number << 8 | u64::from(*byte)))
}

pub(crate) fn hash(name: &str, seed: i32) -> i32 {
    let hash = name.bytes().fold(seed, |hash, byte| hash.wrapping_mul(HASH_MULTIPLIER) ^ i32::from(byte));
    hash & i32::MAX
}

fn location(bytes: &[u8]) -> Option<Location> {
    let mut location = Location::default();
    let mut at = 0;
    loop {
        let head = *bytes.get(at)?;
        let (kind, length) = (usize::from(head >> 3), usize::from(head & 7) + 1);
        if kind == 0 {
            return Some(location);
        }
        let number = bytes.get(at + 1..at + 1 + length)?;
        *location.get_mut(kind)? = number.iter().fold(0, |number, byte| number << 8 | u64::from(*byte));
        at += 1 + length;
    }
}

fn numbers(bytes: &[u8]) -> Vec<u32> {
    bytes.as_chunks().0.iter().map(|bytes| u32::from_ne_bytes(*bytes)).collect()
}

fn read_at(file: &mut File, at: u64, length: u64) -> Option<Vec<u8>> {
    read_up_to(file, at, length).filter(|bytes| bytes.len() as u64 == length)
}

fn read_up_to(file: &mut File, at: u64, length: u64) -> Option<Vec<u8>> {
    if length > MAX_SIZE {
        return None;
    }
    file.seek(SeekFrom::Start(at)).ok()?;
    let mut bytes = Vec::with_capacity(length as usize);
    file.take(length).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

#[cfg(test)]
#[path = "jimage_test.rs"]
mod jimage_test;
