//! Warns at build time when a vendored server archive is a Git LFS pointer
//! (`TECHNICAL_DEBT.md` #21). A clone made without `git-lfs` leaves a
//! ~130-byte text file at each LFS path; `include_bytes!` embeds it happily,
//! and the app only refuses it at install time. A warning, not an error: a
//! build without the archives is still a working editor (servers can be
//! pointed at an installed copy), and the release workflow already refuses
//! to package one.

use std::fs::File;
use std::io::Read;
use std::path::Path;

const ARCHIVES: [&str; 3] = [
    "../../vendor/lsp-servers/jdtls-1.60.0.tar.gz",
    "../../vendor/lsp-servers/kotlin-language-server-1.3.13.zip",
    "../../vendor/lsp-servers/java-debug-plugin-0.53.2.jar",
];

const LFS_POINTER_PREFIX: &[u8] = b"version https://git-lfs.github.com/spec/v1";

fn main() {
    for archive in ARCHIVES {
        println!("cargo:rerun-if-changed={archive}");
        if is_lfs_pointer(Path::new(archive)) {
            println!(
                "cargo:warning={archive} is a Git LFS pointer, not the archive: the bundled \
                 server will refuse to install. Install git-lfs and run `git lfs pull` in \
                 spring-foxgarden, then rebuild"
            );
        }
    }
}

fn is_lfs_pointer(path: &Path) -> bool {
    let mut head = [0u8; LFS_POINTER_PREFIX.len()];
    File::open(path)
        .and_then(|mut file| file.read_exact(&mut head))
        .is_ok_and(|()| head == LFS_POINTER_PREFIX)
}
