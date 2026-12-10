//! The store's file layer.
//!
//! Every disk operation the store makes goes through this module, with the same names and
//! shapes as `std::fs`, so a call site changes only its `use` line. The operations are answered
//! by a [`Vault`]: on the desktop that is the file system itself ([`Disk`], the default), and a
//! build without a disk, such as the browser or an Obsidian plugin, installs its own with
//! [`set_vault`] before the store is used.
//!
//! The seam is process-wide and is set at most once. Tests use the default.

use std::ffi::OsString;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::SystemTime;

/// What a path is, as far as the store cares.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Meta {
    pub len: u64,
    pub file: bool,
    pub dir: bool,
    pub symlink: bool,
    pub modified: Option<SystemTime>,
}

impl Meta {
    pub fn len(&self) -> u64 {
        self.len
    }
    pub fn is_file(&self) -> bool {
        self.file
    }
    pub fn is_dir(&self) -> bool {
        self.dir
    }
    pub fn is_symlink(&self) -> bool {
        self.symlink
    }
    /// The kind of entry, as `std::fs::Metadata::file_type` gives it.
    pub fn file_type(&self) -> Meta {
        *self
    }
    pub fn modified(&self) -> io::Result<SystemTime> {
        self.modified.ok_or_else(|| io::Error::new(io::ErrorKind::Unsupported, "no modification time"))
    }
}

/// One entry of a folder listing.
#[derive(Clone, Debug)]
pub struct Entry {
    path: PathBuf,
    meta: Meta,
}

impl Entry {
    pub fn new(path: PathBuf, meta: Meta) -> Entry {
        Entry { path, meta }
    }
    pub fn path(&self) -> PathBuf {
        self.path.clone()
    }
    pub fn file_name(&self) -> OsString {
        self.path.file_name().map(|n| n.to_os_string()).unwrap_or_default()
    }
    pub fn is_file(&self) -> bool {
        self.meta.file
    }
    pub fn is_dir(&self) -> bool {
        self.meta.dir
    }
    pub fn is_symlink(&self) -> bool {
        self.meta.symlink
    }
    /// What the entry is, without following a symbolic link.
    pub fn meta(&self) -> Meta {
        self.meta
    }
    /// The entry's metadata, as `std::fs::DirEntry::metadata` gives it (without following links).
    pub fn metadata(&self) -> io::Result<Meta> {
        Ok(self.meta)
    }
    /// The kind of entry, as `std::fs::DirEntry::file_type` gives it.
    pub fn file_type(&self) -> io::Result<Meta> {
        Ok(self.meta)
    }
}

/// A folder listing, in the same shape `std::fs::read_dir` gives.
pub type ReadDir = std::vec::IntoIter<io::Result<Entry>>;

/// The operations the store needs from a file system.
pub trait Vault: Send + Sync {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>>;
    fn read_to_string(&self, path: &Path) -> io::Result<String>;
    /// The first `want` bytes of a file (fewer if it is shorter).
    fn read_prefix(&self, path: &Path, want: usize) -> io::Result<Vec<u8>>;
    /// Writes the file, replacing what was there.
    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()>;
    /// Writes a new file; fails if the path already exists.
    fn create_new(&self, path: &Path, bytes: &[u8]) -> io::Result<()>;
    /// What the path is, following a symbolic link.
    fn metadata(&self, path: &Path) -> io::Result<Meta>;
    /// What the path is, without following a symbolic link.
    fn symlink_metadata(&self, path: &Path) -> io::Result<Meta>;
    fn read_dir(&self, path: &Path) -> io::Result<ReadDir>;
    fn create_dir(&self, path: &Path) -> io::Result<()>;
    fn create_dir_all(&self, path: &Path) -> io::Result<()>;
    fn remove_file(&self, path: &Path) -> io::Result<()>;
    fn remove_dir_all(&self, path: &Path) -> io::Result<()>;
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()>;
    fn copy(&self, from: &Path, to: &Path) -> io::Result<u64>;
    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf>;
    fn remove_dir(&self, path: &Path) -> io::Result<()>;
    fn read_link(&self, path: &Path) -> io::Result<PathBuf>;
    /// A reader over the file, for a stream too large to hold in memory.
    fn open_read(&self, path: &Path) -> io::Result<Box<dyn Read + Send>>;
}

/// The desktop's file system, through `std::fs`.
#[derive(Debug, Default)]
pub struct Disk;

fn meta_of(m: std::fs::Metadata) -> Meta {
    let ft = m.file_type();
    Meta { len: m.len(), file: ft.is_file(), dir: ft.is_dir(), symlink: ft.is_symlink(), modified: m.modified().ok() }
}

impl Vault for Disk {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        std::fs::read(path)
    }
    fn read_to_string(&self, path: &Path) -> io::Result<String> {
        std::fs::read_to_string(path)
    }
    fn read_prefix(&self, path: &Path, want: usize) -> io::Result<Vec<u8>> {
        let mut file = std::fs::File::open(path)?;
        let mut buffer = vec![0u8; want];
        let read = file.read(&mut buffer)?;
        buffer.truncate(read);
        Ok(buffer)
    }
    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        std::fs::write(path, bytes)
    }
    fn create_new(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(path)?;
        if let Err(error) = file.write_all(bytes) {
            // The file was made here, so a failed write leaves nothing behind.
            drop(file);
            let _ = std::fs::remove_file(path);
            return Err(error);
        }
        Ok(())
    }
    fn metadata(&self, path: &Path) -> io::Result<Meta> {
        std::fs::metadata(path).map(meta_of)
    }
    fn symlink_metadata(&self, path: &Path) -> io::Result<Meta> {
        std::fs::symlink_metadata(path).map(meta_of)
    }
    fn read_dir(&self, path: &Path) -> io::Result<ReadDir> {
        let entries: Vec<io::Result<Entry>> = std::fs::read_dir(path)?
            .map(|entry| {
                let entry = entry?;
                let meta = std::fs::symlink_metadata(entry.path()).map(meta_of)?;
                Ok(Entry::new(entry.path(), meta))
            })
            .collect();
        Ok(entries.into_iter())
    }
    fn create_dir(&self, path: &Path) -> io::Result<()> {
        std::fs::create_dir(path)
    }
    fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        std::fs::create_dir_all(path)
    }
    fn remove_file(&self, path: &Path) -> io::Result<()> {
        std::fs::remove_file(path)
    }
    fn remove_dir_all(&self, path: &Path) -> io::Result<()> {
        std::fs::remove_dir_all(path)
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        std::fs::rename(from, to)
    }
    fn copy(&self, from: &Path, to: &Path) -> io::Result<u64> {
        std::fs::copy(from, to)
    }
    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        std::fs::canonicalize(path)
    }
    fn remove_dir(&self, path: &Path) -> io::Result<()> {
        std::fs::remove_dir(path)
    }
    fn read_link(&self, path: &Path) -> io::Result<PathBuf> {
        std::fs::read_link(path)
    }
    fn open_read(&self, path: &Path) -> io::Result<Box<dyn Read + Send>> {
        Ok(Box::new(std::fs::File::open(path)?))
    }
}

static VAULT: OnceLock<Box<dyn Vault>> = OnceLock::new();

/// The file system the store is using. The desktop's [`Disk`] unless [`set_vault`] ran first.
pub fn vault() -> &'static dyn Vault {
    VAULT.get_or_init(|| Box::new(Disk)).as_ref()
}

/// Installs the file system for this process. It can be set once, before the store is first
/// used; a later call returns the vault it was given back.
pub fn set_vault(vault_impl: Box<dyn Vault>) -> Result<(), Box<dyn Vault>> {
    VAULT.set(vault_impl)
}

// ---- The `std::fs` shaped functions the store calls ----

pub fn read(path: impl AsRef<Path>) -> io::Result<Vec<u8>> {
    vault().read(path.as_ref())
}
pub fn read_to_string(path: impl AsRef<Path>) -> io::Result<String> {
    vault().read_to_string(path.as_ref())
}
pub fn read_prefix(path: impl AsRef<Path>, want: usize) -> io::Result<Vec<u8>> {
    vault().read_prefix(path.as_ref(), want)
}
pub fn write(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    vault().write(path.as_ref(), bytes.as_ref())
}
pub fn create_new(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    vault().create_new(path.as_ref(), bytes.as_ref())
}
pub fn metadata(path: impl AsRef<Path>) -> io::Result<Meta> {
    vault().metadata(path.as_ref())
}
pub fn symlink_metadata(path: impl AsRef<Path>) -> io::Result<Meta> {
    vault().symlink_metadata(path.as_ref())
}
pub fn read_dir(path: impl AsRef<Path>) -> io::Result<ReadDir> {
    vault().read_dir(path.as_ref())
}
pub fn create_dir(path: impl AsRef<Path>) -> io::Result<()> {
    vault().create_dir(path.as_ref())
}
pub fn create_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    vault().create_dir_all(path.as_ref())
}
pub fn remove_file(path: impl AsRef<Path>) -> io::Result<()> {
    vault().remove_file(path.as_ref())
}
pub fn remove_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    vault().remove_dir_all(path.as_ref())
}
pub fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<()> {
    vault().rename(from.as_ref(), to.as_ref())
}
pub fn copy(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<u64> {
    vault().copy(from.as_ref(), to.as_ref())
}
pub fn canonicalize(path: impl AsRef<Path>) -> io::Result<PathBuf> {
    vault().canonicalize(path.as_ref())
}
pub fn remove_dir(path: impl AsRef<Path>) -> io::Result<()> {
    vault().remove_dir(path.as_ref())
}
pub fn read_link(path: impl AsRef<Path>) -> io::Result<PathBuf> {
    vault().read_link(path.as_ref())
}
pub fn open_read(path: impl AsRef<Path>) -> io::Result<Box<dyn Read + Send>> {
    vault().open_read(path.as_ref())
}

// ---- The path questions the store asks (`Path::is_file` and friends, through the vault) ----

/// Whether the path is a regular file, following a symbolic link. False when it cannot be read.
pub fn is_file(path: impl AsRef<Path>) -> bool {
    metadata(path).is_ok_and(|m| m.file)
}
/// Whether the path is a folder, following a symbolic link. False when it cannot be read.
pub fn is_dir(path: impl AsRef<Path>) -> bool {
    metadata(path).is_ok_and(|m| m.dir)
}
/// Whether anything is at the path, following a symbolic link.
pub fn exists(path: impl AsRef<Path>) -> bool {
    metadata(path).is_ok()
}
/// Whether the path itself is a symbolic link.
pub fn is_symlink(path: impl AsRef<Path>) -> bool {
    symlink_metadata(path).is_ok_and(|m| m.symlink)
}
