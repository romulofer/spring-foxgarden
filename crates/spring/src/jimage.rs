//! `lib/modules`, where a JDK from 9 on keeps its own classes: an index by
//! name, then the files, none of them compressed as JDKs are shipped. Only what
//! one class takes is read of its 140 MB.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Mutex;

use crate::class_names::is_offered;

const MAGIC: u32 = 0xCAFE_DADA;
const HEADER_SIZE: u64 = 28;
pub(crate) const HASH_MULTIPLIER: i32 = 0x0100_0193;
/// Far above any class. A length read from a broken file is not trusted.
const MAX_SIZE: u64 = 16 << 20;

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
        if location[COMPRESSED] != 0 {
            return None;
        }
        read_at(file, self.contents.checked_add(location[OFFSET])?, location[SIZE])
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
        let bytes = read_up_to(file, self.strings.checked_add(offset)?, 512)?;
        let end = bytes.iter().position(|byte| *byte == 0)?;
        String::from_utf8(bytes[..end].to_vec()).ok()
    }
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
