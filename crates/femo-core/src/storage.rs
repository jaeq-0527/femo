//! Storage layer. The engine never touches the filesystem directly; it works
//! through `Dir`, a folder the user picked. Paths inside a `Dir` are relative and
//! use `/` on every platform.
//!
//! - Windows / Mac / Linux: `LocalDir` (plain files).
//! - Android: implemented on the app side over the folder picker (Storage Access
//!   Framework document URIs). All image and safety logic stays shared.

use std::fs;
use std::path::{Path, PathBuf};

use walkdir::WalkDir;

use crate::{FemoError, Result};

#[derive(Debug, Clone)]
pub struct FileMeta {
    pub rel: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Default)]
pub struct Listing {
    pub files: Vec<FileMeta>,
    /// Every subfolder (including empty ones), relative.
    pub dirs: Vec<String>,
}

/// A folder the user picked: the media folder, or the "Save to" destination.
///
/// Durability contract (power loss / battery dying): when `write` or `flush`
/// returns Ok, the data must be on storage, not just in a cache. The engine relies
/// on this to guarantee the backup is physically saved before any original changes.
pub trait Dir: Send + Sync {
    /// The folder's own name, e.g. "Media".
    fn name(&self) -> String;
    /// Human-readable location for logs and messages.
    fn location(&self) -> String;
    /// Every file and subfolder, recursively.
    fn list(&self) -> Result<Listing>;
    fn read(&self, rel: &str) -> Result<Vec<u8>>;
    /// The first `max` bytes (enough to read an image header). Default reads all.
    fn read_head(&self, rel: &str, max: usize) -> Result<Vec<u8>> {
        let mut v = self.read(rel)?;
        v.truncate(max);
        Ok(v)
    }
    fn exists(&self, rel: &str) -> bool;
    fn size(&self, rel: &str) -> Result<u64>;
    fn create_dir_all(&self, rel: &str) -> Result<()>;
    /// Create or replace a file. Must never leave a half-written file in place
    /// (write to a temp name, flush it to storage, then swap).
    fn write(&self, rel: &str, data: &[u8]) -> Result<()>;
    /// Make sure a file, and the folder entry pointing to it, are on storage.
    /// Called after fast copies that bypass `write`. Default: nothing extra needed.
    fn flush(&self, _rel: &str) -> Result<()> {
        Ok(())
    }
    /// Rename a file or folder within this `Dir`.
    fn rename(&self, from: &str, to: &str) -> Result<()>;
    fn remove_dir_all(&self, rel: &str) -> Result<()>;
    /// Free space on the drive holding this folder.
    fn available_space(&self) -> Result<u64>;
    /// Plain filesystem path, if there is one (enables fast copies).
    fn local_path(&self, _rel: &str) -> Option<PathBuf> {
        None
    }
    /// True if `other` lives inside this folder.
    fn contains(&self, _other: &dyn Dir) -> bool {
        false
    }
}

/// Copy one file between folders and verify the size written.
pub(crate) fn copy_file(src: &dyn Dir, rel: &str, dst: &dyn Dir, dst_rel: &str, expected: u64) -> Result<u64> {
    match (src.local_path(rel), dst.local_path(dst_rel)) {
        (Some(a), Some(b)) => {
            copy_durable(&a, &b)?;
        }
        _ => {
            let data = src.read(rel)?;
            dst.write(dst_rel, &data)?;
        }
    }
    let written = dst.size(dst_rel)?;
    if written != expected {
        return Err(FemoError::Io {
            path: PathBuf::from(format!("{}/{dst_rel}", dst.location())),
            source: std::io::Error::other(format!("copy incomplete: {written} of {expected} bytes")),
        });
    }
    Ok(written)
}

pub(crate) fn join(a: &str, b: &str) -> String {
    match (a.is_empty(), b.is_empty()) {
        (true, _) => b.to_string(),
        (_, true) => a.to_string(),
        _ => format!("{a}/{b}"),
    }
}

/// Flush a folder's entries (new/renamed files) to storage. Not supported on
/// Windows, where NTFS journals metadata itself, so errors are ignored there.
fn sync_dir(dir: &Path) -> Result<()> {
    match fs::File::open(dir).and_then(|f| f.sync_all()) {
        Ok(()) => Ok(()),
        Err(_) if cfg!(windows) => Ok(()),
        Err(e) => Err(FemoError::Io { path: dir.to_path_buf(), source: e }),
    }
}

fn sync_file(p: &Path) -> Result<()> {
    // Windows needs write access to flush a file to disk.
    fs::OpenOptions::new().write(true).open(p).and_then(|f| f.sync_all()).map_err(io(p))?;
    if let Some(parent) = p.parent() {
        sync_dir(parent)?;
    }
    Ok(())
}

/// Copy a file's bytes into a brand-new file and flush it to storage.
///
/// Deliberately not `fs::copy`: on Windows that also copies the read-only
/// attribute, and a read-only copy can't then be flushed ("Access is denied").
/// The backup copy is an ordinary, writable file with identical contents.
fn copy_durable(src: &Path, dest: &Path) -> Result<u64> {
    let mut from = fs::File::open(src).map_err(io(src))?;
    let mut to = fs::File::create(dest).map_err(io(dest))?;
    let n = std::io::copy(&mut from, &mut to).map_err(io(dest))?;
    to.sync_all().map_err(io(dest))?;
    if let Some(parent) = dest.parent() {
        sync_dir(parent)?;
    }
    Ok(n)
}

/// Windows refuses to replace or delete a read-only file. Clear the attribute
/// first. (Elsewhere, replacing depends on the folder's permissions, not the
/// file's, so nothing is needed.)
#[cfg(windows)]
fn make_writable(p: &Path) {
    if let Ok(meta) = fs::symlink_metadata(p) {
        let mut perm = meta.permissions();
        if perm.readonly() {
            perm.set_readonly(false);
            let _ = fs::set_permissions(p, perm);
        }
    }
}

#[cfg(not(windows))]
fn make_writable(_p: &Path) {}

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> FemoError + '_ {
    move |source| FemoError::Io { path: path.to_path_buf(), source }
}

/// A folder on a normal filesystem (Windows, Mac, Linux).
#[derive(Debug, Clone)]
pub struct LocalDir {
    root: PathBuf,
}

impl LocalDir {
    /// Open an existing folder.
    pub fn open(path: &Path) -> Result<Self> {
        if !path.is_dir() {
            return Err(FemoError::NotAFolder(path.to_path_buf()));
        }
        // dunce gives normal "C:\..." paths on Windows instead of the "\\?\C:\..." form.
        let root = dunce::canonicalize(path).map_err(io(path))?;
        Ok(Self { root })
    }

    /// Open a folder, creating it if it doesn't exist (for a "Save to" location).
    pub fn open_or_create(path: &Path) -> Result<Self> {
        fs::create_dir_all(path).map_err(io(path))?;
        Self::open(path)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn p(&self, rel: &str) -> PathBuf {
        if rel.is_empty() {
            self.root.clone()
        } else {
            self.root.join(rel)
        }
    }
}

impl Dir for LocalDir {
    fn name(&self) -> String {
        self.root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }

    fn location(&self) -> String {
        self.root.display().to_string()
    }

    fn list(&self) -> Result<Listing> {
        let mut out = Listing::default();
        for e in WalkDir::new(&self.root).min_depth(1).follow_links(false) {
            let e = e.map_err(|err| FemoError::Io {
                path: self.root.clone(),
                source: std::io::Error::other(err.to_string()),
            })?;
            let rel = e.path().strip_prefix(&self.root).unwrap().to_string_lossy().replace('\\', "/");
            if e.file_type().is_dir() {
                out.dirs.push(rel);
            } else if e.file_type().is_file() && !rel.ends_with(".femo-tmp") {
                let bytes = e.metadata().map(|m| m.len()).unwrap_or(0);
                out.files.push(FileMeta { rel, bytes });
            }
        }
        Ok(out)
    }

    fn read(&self, rel: &str) -> Result<Vec<u8>> {
        let p = self.p(rel);
        fs::read(&p).map_err(io(&p))
    }

    fn read_head(&self, rel: &str, max: usize) -> Result<Vec<u8>> {
        use std::io::Read;
        let p = self.p(rel);
        let f = fs::File::open(&p).map_err(io(&p))?;
        let mut buf = Vec::with_capacity(max.min(1 << 20));
        f.take(max as u64).read_to_end(&mut buf).map_err(io(&p))?;
        Ok(buf)
    }

    fn exists(&self, rel: &str) -> bool {
        self.p(rel).exists()
    }

    fn size(&self, rel: &str) -> Result<u64> {
        let p = self.p(rel);
        Ok(fs::metadata(&p).map_err(io(&p))?.len())
    }

    fn create_dir_all(&self, rel: &str) -> Result<()> {
        let p = self.p(rel);
        fs::create_dir_all(&p).map_err(io(&p))?;
        if let Some(parent) = p.parent() {
            sync_dir(parent)?;
        }
        Ok(())
    }

    fn write(&self, rel: &str, data: &[u8]) -> Result<()> {
        let p = self.p(rel);
        let mut name = p.file_name().unwrap_or_default().to_os_string();
        name.push(".femo-tmp");
        let tmp = p.with_file_name(name);
        {
            use std::io::Write;
            let mut f = fs::File::create(&tmp).map_err(io(&tmp))?;
            f.write_all(data).map_err(io(&tmp))?;
            f.sync_all().map_err(io(&tmp))?; // on storage before it replaces anything
        }
        // Shrinking in place replaces the original; it may be marked read-only
        // (common for files copied off a handheld or SD card).
        make_writable(&p);
        fs::rename(&tmp, &p).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            FemoError::Io { path: p.clone(), source: e }
        })?;
        if let Some(parent) = p.parent() {
            sync_dir(parent)?;
        }
        Ok(())
    }

    fn flush(&self, rel: &str) -> Result<()> {
        sync_file(&self.p(rel))
    }

    fn rename(&self, from: &str, to: &str) -> Result<()> {
        let (a, b) = (self.p(from), self.p(to));
        fs::rename(&a, &b).map_err(io(&b))?;
        if let Some(parent) = b.parent() {
            sync_dir(parent)?;
        }
        Ok(())
    }

    fn remove_dir_all(&self, rel: &str) -> Result<()> {
        let p = self.p(rel);
        if fs::remove_dir_all(&p).is_ok() {
            return Ok(());
        }
        // Read-only files block deletion on Windows: clear them and retry.
        for e in WalkDir::new(&p).into_iter().filter_map(|e| e.ok()) {
            make_writable(e.path());
        }
        fs::remove_dir_all(&p).map_err(io(&p))
    }

    fn available_space(&self) -> Result<u64> {
        fs4::available_space(&self.root).map_err(io(&self.root))
    }

    fn local_path(&self, rel: &str) -> Option<PathBuf> {
        Some(self.p(rel))
    }

    fn contains(&self, other: &dyn Dir) -> bool {
        other.local_path("").map(|o| o.starts_with(&self.root)).unwrap_or(false)
    }
}
