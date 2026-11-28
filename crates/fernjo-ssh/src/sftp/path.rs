//! Remote paths and names. Everything from the server is bytes and untrusted.

use super::{MAX_NAME_LEN, MAX_NEW_NAME_LEN, MAX_PATH_LEN, SftpError};

/// An absolute path on the server: at most 4096 bytes and no NUL. It need not be UTF-8. Repeated
/// and trailing slashes are dropped; `.` and `..` are left to the server.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RemotePath(Vec<u8>);

impl RemotePath {
    pub fn new(bytes: Vec<u8>) -> Result<Self, SftpError> {
        if bytes.first() != Some(&b'/') || bytes.len() > MAX_PATH_LEN || bytes.contains(&0) {
            return Err(SftpError::InvalidPath);
        }
        let mut path = Vec::with_capacity(bytes.len());
        for part in bytes.split(|b| *b == b'/').filter(|part| !part.is_empty()) {
            path.push(b'/');
            path.extend_from_slice(part);
        }
        if path.is_empty() {
            path.push(b'/');
        }
        Ok(Self(path))
    }

    /// The entry `name` of this folder. `name` is one component: not empty, not `.` or `..`, and
    /// without `/` or NUL ([`SftpError::InvalidName`]).
    pub fn join(&self, name: &[u8]) -> Result<Self, SftpError> {
        if matches!(name, b"" | b"." | b"..") || name.iter().any(|b| matches!(b, b'/' | 0)) {
            return Err(SftpError::InvalidName);
        }
        let mut path = self.0.clone();
        if !path.ends_with(b"/") {
            path.push(b'/');
        }
        path.extend_from_slice(name);
        Self::new(path)
    }

    /// The folder this path is in; `None` for `/`.
    pub fn parent(&self) -> Option<Self> {
        let slash = self.last_slash()?;
        Some(Self(self.0[..slash.max(1)].to_vec()))
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// The last component; `None` for `/`.
    pub fn file_name(&self) -> Option<&[u8]> {
        self.last_slash().map(|slash| &self.0[slash + 1..])
    }

    /// The path as it may be shown, see [`display_name`].
    pub fn display(&self) -> String {
        display_name(&self.0)
    }

    /// `/`, then every level down to this path.
    pub fn crumbs(&self) -> Vec<Self> {
        let mut crumbs: Vec<Self> =
            std::iter::successors(Some(self.clone()), Self::parent).collect();
        crumbs.reverse();
        crumbs
    }

    /// Where the last component starts; `None` for `/`.
    fn last_slash(&self) -> Option<usize> {
        if self.0.len() == 1 {
            return None;
        }
        self.0.iter().rposition(|b| *b == b'/')
    }
}

/// Whether a name from a listing can be used: not empty, at most 1024 bytes, without `/` or NUL.
/// `.` and `..` pass; whoever reads a listing skips them first.
pub(super) fn is_listed_name(name: &[u8]) -> bool {
    !name.is_empty() && name.len() <= MAX_NAME_LEN && !name.iter().any(|b| matches!(b, b'/' | 0))
}

/// A name or path as it may be shown: lossy UTF-8, with control characters and the characters that
/// change the direction of text replaced by U+FFFD, so a name cannot pose as another one.
pub fn display_name(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .chars()
        .map(|c| match c {
            '\u{061c}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}' => char::REPLACEMENT_CHARACTER,
            c if c.is_control() => char::REPLACEMENT_CHARACTER,
            c => c,
        })
        .collect()
}

/// Whether the user may give this name to a new or renamed entry.
pub fn check_new_name(name: &str) -> Result<(), SftpError> {
    if matches!(name, "" | "." | "..")
        || name.len() > MAX_NEW_NAME_LEN
        || name.contains(['/', '\0'])
    {
        return Err(SftpError::InvalidName);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(text: &str) -> RemotePath {
        RemotePath::new(text.as_bytes().to_vec()).unwrap()
    }

    #[test]
    fn display_name_marks_control_and_bidi_characters() {
        assert_eq!(display_name("a b é 漢".as_bytes()), "a b é 漢");
        assert_eq!(
            display_name(b"a\0\x07\n\x1b\x7f"),
            "a\u{fffd}\u{fffd}\u{fffd}\u{fffd}\u{fffd}"
        );
        // C1 control characters and a byte that is not UTF-8.
        assert_eq!(
            display_name(b"\xc2\x85\xc2\x9f\xff"),
            "\u{fffd}\u{fffd}\u{fffd}"
        );
        for mark in [
            '\u{061c}', '\u{200e}', '\u{200f}', '\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}',
            '\u{202e}', '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}',
        ] {
            assert_eq!(
                display_name(format!("a{mark}b").as_bytes()),
                "a\u{fffd}b",
                "U+{:04X}",
                u32::from(mark)
            );
        }
        // Neighbours of those ranges stay.
        let kept = "\u{200d}\u{2010}\u{2029}\u{202f}\u{2065}\u{206a}";
        assert_eq!(display_name(kept.as_bytes()), kept);
    }

    #[test]
    fn new_names_follow_the_rules() {
        let too_long = "a".repeat(256);
        for name in ["", ".", "..", "a/b", "a\0", too_long.as_str()] {
            assert_eq!(
                check_new_name(name),
                Err(SftpError::InvalidName),
                "{name:?}"
            );
        }
        let longest = "a".repeat(255);
        for name in [longest.as_str(), "...", ".hidden", "a b", "é"] {
            assert_eq!(check_new_name(name), Ok(()), "{name:?}");
        }
        // The limit counts bytes, not characters.
        assert_eq!(
            check_new_name(&"é".repeat(128)),
            Err(SftpError::InvalidName)
        );
    }

    #[test]
    fn paths_join_and_walk_up() {
        let root = path("/");
        assert_eq!(root.parent(), None);
        assert_eq!(root.file_name(), None);
        assert_eq!(root.crumbs(), [path("/")]);

        let deep = path("/a/b");
        assert_eq!(root.join(b"a").unwrap().join(b"b").unwrap(), deep);
        assert_eq!(deep.as_bytes(), b"/a/b");
        assert_eq!(deep.file_name(), Some(&b"b"[..]));
        assert_eq!(deep.parent(), Some(path("/a")));
        assert_eq!(deep.parent().unwrap().parent(), Some(path("/")));
        assert_eq!(deep.crumbs(), [path("/"), path("/a"), path("/a/b")]);
        assert_eq!(path("//a///b/").as_bytes(), b"/a/b");
        assert_eq!(deep.display(), "/a/b");
        assert_eq!(path("/a\u{202e}").display(), "/a\u{fffd}");
    }

    #[test]
    fn unusable_paths_and_names_are_refused() {
        for bytes in [&b""[..], b"a", b"./a", b"/a\0"] {
            assert_eq!(
                RemotePath::new(bytes.to_vec()),
                Err(SftpError::InvalidPath),
                "{bytes:?}"
            );
        }
        let longest = [b"/".to_vec(), vec![b'a'; 4095]].concat();
        let longest = RemotePath::new(longest).unwrap();
        assert_eq!(
            RemotePath::new([b"/".to_vec(), vec![b'a'; 4096]].concat()),
            Err(SftpError::InvalidPath)
        );
        assert_eq!(longest.join(b"b"), Err(SftpError::InvalidPath));
        for name in [&b""[..], b".", b"..", b"a/b", b"a\0"] {
            assert_eq!(
                path("/a").join(name),
                Err(SftpError::InvalidName),
                "{name:?}"
            );
        }
        assert_eq!(path("/a").join(b"\xff").unwrap().as_bytes(), b"/a/\xff");
    }
}
