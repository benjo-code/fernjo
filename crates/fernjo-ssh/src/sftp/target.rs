//! The local side of a download: what is where in the chosen folder, the temporary file and the
//! step that gives it its name. Everything here blocks; a job calls it on tokio's blocking pool.
//!
//! On Unix only its owner can open a temporary file while it is written. It gets its mode just
//! before it takes its name: the permission bits of the file it replaces, or those of a new file.
//!
//! The standard library cannot open a file relative to a folder without following links, so a
//! check and the step after it are two calls: whatever another program on this device puts there
//! in between is not seen. The server cannot do that; a job never creates a link.

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use super::local::{folded, same_file_name};
use super::{Platform, temp_name};

/// Longest name of a temporary file, in bytes.
const MAX_TEMP_NAME_LEN: usize = 255;
/// The Unix mode of a temporary file while it does not have its name.
const PRIVATE_MODE: u32 = 0o600;
/// The Unix mode a new file is asked for; the system takes away what the user does not give.
#[cfg(unix)]
const NEW_FILE_MODE: u32 = 0o666;

/// What the file system reports to tell one file or folder from every other: device and inode on
/// Unix, the canonical path on Windows.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum Identity {
    #[cfg(unix)]
    Node(u64, u64),
    #[cfg(not(unix))]
    Path(PathBuf),
}

#[cfg(unix)]
fn identity(_path: &Path, found: &fs::Metadata) -> Identity {
    use std::os::unix::fs::MetadataExt;
    Identity::Node(found.dev(), found.ino())
}

/// Some volumes cannot say what a path's canonical form is; the path as given stands in then.
#[cfg(not(unix))]
fn identity(path: &Path, _found: &fs::Metadata) -> Identity {
    Identity::Path(fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()))
}

/// What is at a path, a link itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Found {
    Nothing,
    File(Identity),
    Folder(Identity),
    /// A symbolic link or, on Windows, a junction.
    Link,
    /// Neither file nor folder nor link.
    Special,
}

pub(super) fn look(path: &Path) -> io::Result<Found> {
    Ok(look_with(path)?.0)
}

/// [`look`], with what the file system said about the entry, if there is one.
fn look_with(path: &Path) -> io::Result<(Found, Option<fs::Metadata>)> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok((Found::Nothing, None));
        }
        Err(error) => return Err(error),
    };
    let kind = metadata.file_type();
    // A junction counts as a link.
    let found = if kind.is_symlink() {
        Found::Link
    } else if kind.is_dir() {
        Found::Folder(identity(path, &metadata))
    } else if kind.is_file() {
        Found::File(identity(path, &metadata))
    } else {
        Found::Special
    };
    Ok((found, Some(metadata)))
}

/// The name `name`, a result of [`super::local_name`] or [`temp_name`], as the system takes it.
#[cfg(unix)]
fn os_name(name: &[u8]) -> Option<OsString> {
    use std::os::unix::ffi::OsStringExt;
    Some(OsString::from_vec(name.to_vec()))
}

#[cfg(not(unix))]
fn os_name(name: &[u8]) -> Option<OsString> {
    String::from_utf8(name.to_vec()).ok().map(OsString::from)
}

#[cfg(unix)]
fn name_bytes(name: &OsStr) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    name.as_bytes().to_vec()
}

#[cfg(not(unix))]
fn name_bytes(name: &OsStr) -> Vec<u8> {
    name.to_string_lossy().into_owned().into_bytes()
}

/// The path of the entry `name` in `folder`; `None` unless the system reads `name` as exactly one
/// name inside it. The name rules already see to that; this is the last gate before the disk.
pub(super) fn child(folder: &Path, name: &[u8]) -> Option<PathBuf> {
    let name = os_name(name)?;
    let mut parts = Path::new(&name).components();
    match (parts.next(), parts.next()) {
        (Some(Component::Normal(part)), None) if part == name => Some(folder.join(&name)),
        _ => None,
    }
}

/// Why nothing may be written into a folder.
#[derive(Debug)]
pub(super) enum Blocked {
    Link,
    NotAFolder,
    Io(io::Error),
}

impl std::fmt::Display for Blocked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Link => f.write_str("A link is in the way; nothing is written through a link."),
            Self::NotAFolder => f.write_str("The target is not a folder."),
            Self::Io(error) => write!(f, "It could not be written: {error}."),
        }
    }
}

/// Checks every folder from `root`, the chosen one, down to `folder` inside it: each must be a
/// real folder, not a link or junction.
pub(super) fn check_folders(root: &Path, folder: &Path) -> Result<(), Blocked> {
    let below = folder
        .ancestors()
        .take_while(|at| *at != root)
        .collect::<Vec<_>>();
    for at in std::iter::once(root).chain(below.into_iter().rev()) {
        match look(at) {
            Ok(Found::Folder(_)) => {}
            Ok(Found::Link) => return Err(Blocked::Link),
            Ok(_) => return Err(Blocked::NotAFolder),
            Err(error) => return Err(Blocked::Io(error)),
        }
    }
    Ok(())
}

/// The names in the folders that were asked about, in the form [`folded`] compares.
#[derive(Debug, Default)]
pub(super) struct Listings(HashMap<PathBuf, HashSet<Vec<u8>>>);

impl Listings {
    /// Whether `folder` has an entry that goes by `name` ([`same_file_name`]). The folder is read
    /// again before the answer is no.
    fn has(&mut self, folder: &Path, name: &[u8]) -> io::Result<bool> {
        let platform = Platform::current();
        let wanted = folded(name, platform);
        if self.0.get(folder).is_some_and(|n| n.contains(&wanted)) {
            return Ok(true);
        }
        let names = fs::read_dir(folder)?
            .map(|entry| Ok(folded(&name_bytes(&entry?.file_name()), platform)))
            .collect::<io::Result<HashSet<_>>>()?;
        let has = names.contains(&wanted);
        self.0.insert(folder.to_path_buf(), names);
        Ok(has)
    }

    /// Whether `name`, under which the file system found something in `folder`, is only another
    /// name for an entry the user knows under a different one: a Windows 8.3 short name, or a
    /// folding of the file system that goes beyond letter case.
    ///
    /// Windows tells the entry's real name through the canonical path. Elsewhere, and where it
    /// cannot, no entry of the folder goes by `name` then.
    pub(super) fn is_alias(&mut self, folder: &Path, name: &[u8]) -> io::Result<bool> {
        match real_name(folder, name) {
            Some(real) => Ok(!same_file_name(name, &real, Platform::current())),
            None => Ok(!self.has(folder, name)?),
        }
    }
}

/// The name of the entry that Windows finds under `name` in `folder`, if it can tell.
#[cfg(windows)]
fn real_name(folder: &Path, name: &[u8]) -> Option<Vec<u8>> {
    let real = fs::canonicalize(child(folder, name)?).ok()?;
    real.file_name().map(name_bytes)
}

#[cfg(not(windows))]
fn real_name(_folder: &Path, _name: &[u8]) -> Option<Vec<u8>> {
    None
}

/// A name that is removed again when this is dropped.
#[derive(Debug)]
struct Doomed {
    path: PathBuf,
    /// `fs::remove_file`, but for tests.
    remove: fn(&Path) -> io::Result<()>,
}

impl Drop for Doomed {
    fn drop(&mut self) {
        // Best effort; after a rename nothing is there.
        let _ = (self.remove)(&self.path);
    }
}

/// The temporary file of one download. Dropping it removes the file, so no end of a job, also a
/// dropped future, leaves it behind.
#[derive(Debug)]
pub(super) struct TempFile {
    name: Doomed,
    /// The file itself: its mode is only ever changed through this, never through a path.
    #[cfg(unix)]
    handle: fs::File,
    /// The permission bits a new file gets in this folder.
    #[cfg(unix)]
    new_file_bits: u32,
}

#[cfg(unix)]
impl TempFile {
    /// Gives the file the mode it is to have under its name: the permission bits of the file it
    /// replaces (never setuid, setgid or sticky), or else those of a new file.
    fn take_mode(&self, replaced: Option<&fs::Metadata>) -> io::Result<()> {
        use std::os::unix::fs::MetadataExt;
        let bits = replaced.map_or(self.new_file_bits, |old| old.mode() & 0o777);
        self.set_mode(bits)
    }

    /// Back to the owner alone, for a file that did not get its name after all. Best effort.
    fn make_private(&self) {
        let _ = self.set_mode(PRIVATE_MODE);
    }

    fn set_mode(&self, bits: u32) -> io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        // A volume that does not keep modes may refuse any change, also one that changes nothing.
        if self.handle.metadata()?.permissions().mode() & 0o7777 == bits {
            return Ok(());
        }
        self.handle
            .set_permissions(fs::Permissions::from_mode(bits))
    }
}

/// Elsewhere a file takes what its folder gives.
#[cfg(not(unix))]
impl TempFile {
    fn take_mode(&self, _replaced: Option<&fs::Metadata>) -> io::Result<()> {
        Ok(())
    }

    fn make_private(&self) {}
}

/// A new, empty temporary file in `folder` for the file that is to be named `name`. It is created
/// exclusively: never an existing file, never through a link. On Unix only its owner can open it.
pub(super) fn create_temp(folder: &Path, name: &[u8]) -> io::Result<(TempFile, fs::File)> {
    // What a new file gets here (the umask, or the folder's default ACL) is learnt from one that
    // stays empty and goes at once.
    #[cfg(unix)]
    let new_file_bits = {
        use std::os::unix::fs::MetadataExt;
        let (_probe, file) = create_new(folder, name, NEW_FILE_MODE)?;
        file.metadata()?.mode() & 0o777
    };
    let (name, file) = create_new(folder, name, PRIVATE_MODE)?;
    let temp = TempFile {
        #[cfg(unix)]
        handle: file.try_clone()?,
        #[cfg(unix)]
        new_file_bits,
        name,
    };
    Ok((temp, file))
}

/// Creates a file under a fresh temporary name; `mode` counts on Unix only.
fn create_new(folder: &Path, name: &[u8], mode: u32) -> io::Result<(Doomed, fs::File)> {
    let path = child(folder, &temp_name(name, MAX_TEMP_NAME_LEN))
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidFilename))?;
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(mode);
    }
    #[cfg(not(unix))]
    let _ = mode;
    let file = options.open(&path)?;
    let name = Doomed {
        path,
        remove: |path| fs::remove_file(path),
    };
    Ok((name, file))
}

/// What a temporary file may take the place of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Approval {
    /// Nothing: no file was there.
    New,
    /// This file, which the user agreed to replace.
    Replace(Identity),
}

/// The end of [`commit`].
#[derive(Debug)]
pub(super) enum Committed {
    /// The file has its name.
    Done {
        identity: Identity,
        /// The temporary name, if it could not be removed and the file keeps it as a second one.
        left_over: Option<OsString>,
    },
    /// Something else is at the name than was approved; the temporary file is handed back.
    Changed(TempFile),
}

/// Hands `temp` back, private again.
fn changed(temp: TempFile) -> Result<Committed, Blocked> {
    temp.make_private();
    Ok(Committed::Changed(temp))
}

/// Removes the temporary name of a file that now has its own as well; returns it if it stays.
fn release(temp: TempFile) -> Option<OsString> {
    let path = temp.name.path.clone();
    drop(temp);
    fs::symlink_metadata(&path).ok()?;
    path.file_name().map(OsStr::to_os_string)
}

/// Gives the complete file `temp` the name `path`, if what is there is still what `approval` says.
/// `path` is in the folder of `temp`, inside `root`. An error removes the temporary file.
pub(super) fn commit(
    root: &Path,
    temp: TempFile,
    path: &Path,
    approval: &Approval,
) -> Result<Committed, Blocked> {
    let folder = path.parent().ok_or(Blocked::NotAFolder)?;
    check_folders(root, folder)?;
    let (found, metadata) = look_with(path).map_err(Blocked::Io)?;
    let left_over = match (approval, found) {
        (_, Found::Nothing) => {
            temp.take_mode(None).map_err(Blocked::Io)?;
            // A hard link, unlike a rename, never replaces: what appears after the look stays.
            match fs::hard_link(&temp.name.path, path) {
                Ok(()) => release(temp),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    return changed(temp);
                }
                // The volume has no hard links.
                Err(_) => {
                    if look(path).map_err(Blocked::Io)? != Found::Nothing {
                        return changed(temp);
                    }
                    fs::rename(&temp.name.path, path).map_err(Blocked::Io)?;
                    None
                }
            }
        }
        (Approval::Replace(approved), Found::File(found)) if *approved == found => {
            temp.take_mode(metadata.as_ref()).map_err(Blocked::Io)?;
            fs::rename(&temp.name.path, path).map_err(Blocked::Io)?;
            None
        }
        _ => return changed(temp),
    };
    match look(path).map_err(Blocked::Io)? {
        Found::File(identity) => Ok(Committed::Done {
            identity,
            left_over,
        }),
        // Someone else took the name away at once; there is nothing to remember.
        _ => Err(Blocked::Io(io::Error::other(
            "the file was moved away as soon as it was written",
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_child_is_one_name_inside_the_folder() {
        let folder = Path::new("base");
        assert_eq!(child(folder, b"a b"), Some(folder.join("a b")));
        for name in [&b""[..], b".", b"..", b"a/b", b"/a", b"a/", b"../a"] {
            assert_eq!(child(folder, name), None, "{name:?}");
        }
        #[cfg(windows)]
        for name in [&b"a\\b"[..], b"\\a", b"C:", b"C:a", b"..\\a"] {
            assert_eq!(child(folder, name), None, "{name:?}");
        }
    }

    // On a volume with such aliases the file system itself finds the entry under the other name;
    // here only the question "is this its name?" is asked, so any volume will do.
    #[test]
    fn a_name_no_entry_goes_by_is_an_alias() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path();
        fs::write(folder.join("report-2025-final.txt"), b"").unwrap();
        let mut listings = Listings::default();
        let alias = |listings: &mut Listings, name: &str| {
            listings.is_alias(folder, name.as_bytes()).unwrap()
        };

        assert!(!alias(&mut listings, "report-2025-final.txt"));
        assert!(!alias(&mut listings, "Report-2025-Final.TXT"));
        assert!(alias(&mut listings, "REPORT~1.TXT"));

        // An entry made after the folder was read is found.
        fs::write(folder.join("later"), b"").unwrap();
        assert!(!alias(&mut listings, "later"));
    }

    #[test]
    fn dropping_a_temporary_file_removes_it() {
        let folder = tempfile::tempdir().unwrap();
        let (temp, file) = create_temp(folder.path(), b"a").unwrap();
        let path = temp.name.path.clone();
        let name = path.file_name().unwrap().to_str().unwrap();
        assert!(name.starts_with("a.") && name.ends_with(".fernjo-part"));
        drop(file);
        assert!(path.exists());
        drop(temp);
        assert!(!path.exists());
    }

    #[test]
    fn a_temporary_name_that_stays_is_told() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let path = root.join("a");
        let (mut temp, _) = create_temp(root, b"a").unwrap();
        temp.name.remove = |_| Err(io::ErrorKind::PermissionDenied.into());
        let part = temp.name.path.clone();

        let done = commit(root, temp, &path, &Approval::New).unwrap();

        let Committed::Done { left_over, .. } = done else {
            panic!("{done:?}");
        };
        assert_eq!(left_over.as_deref(), part.file_name());
        assert!(part.exists() && path.exists());
    }

    #[test]
    fn a_commit_never_takes_what_was_not_approved() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let path = root.join("a");
        let written = |bytes: &[u8]| {
            let (temp, _) = create_temp(root, b"a").unwrap();
            fs::write(&temp.name.path, bytes).unwrap();
            temp
        };
        let entries = || fs::read_dir(root).unwrap().count();

        let done = commit(root, written(b"1"), &path, &Approval::New).unwrap();
        let Committed::Done {
            identity: first,
            left_over: None,
        } = done
        else {
            panic!("{done:?}");
        };
        assert_eq!(fs::read(&path).unwrap(), b"1");
        assert_eq!(entries(), 1);

        // A file is there now: "new" does not cover it, and the temporary file comes back.
        let changed = commit(root, written(b"2"), &path, &Approval::New).unwrap();
        let Committed::Changed(temp) = changed else {
            panic!("{changed:?}");
        };
        assert_eq!(fs::read(&path).unwrap(), b"1");
        assert_eq!(entries(), 2);

        let replaced = commit(root, temp, &path, &Approval::Replace(first)).unwrap();
        assert!(matches!(replaced, Committed::Done { .. }), "{replaced:?}");
        assert_eq!(fs::read(&path).unwrap(), b"2");
        assert_eq!(entries(), 1);

        // A folder is never replaced, whatever was approved.
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        let Found::Folder(folder_identity) = look(&path).unwrap() else {
            panic!("a folder");
        };
        let approval = Approval::Replace(folder_identity);
        let kept = commit(root, written(b"3"), &path, &approval).unwrap();
        assert!(matches!(kept, Committed::Changed(_)), "{kept:?}");
        drop(kept);
        assert!(path.is_dir());
        assert_eq!(entries(), 1);
    }
}
