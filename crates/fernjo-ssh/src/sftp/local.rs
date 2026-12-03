//! Local names. A name from the server is untrusted bytes; [`local_name`] is the one way it may
//! become the name of a file or folder on this device.

use std::collections::{HashMap, HashSet};

use unicode_normalization::UnicodeNormalization;

use super::MAX_LOCAL_NAME_LEN;

/// The system whose rules a local name has to follow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Linux,
    Windows,
    MacOs,
}

impl Platform {
    /// The one this build runs on; every other Unix counts as Linux.
    pub fn current() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::Linux
        }
    }

    /// The length of `name` in what the limit counts: UTF-16 units on Windows, else bytes.
    fn length(self, name: &[u8]) -> usize {
        match self {
            Self::Windows => String::from_utf8_lossy(name).encode_utf16().count(),
            Self::Linux | Self::MacOs => name.len(),
        }
    }

    /// Equal for two names that mean the same file here.
    fn key(self, name: &[u8]) -> Vec<u8> {
        match self {
            Self::Linux => name.to_vec(),
            Self::Windows => lowercase(String::from_utf8_lossy(name).chars()),
            Self::MacOs => lowercase(String::from_utf8_lossy(name).nfd()),
        }
    }
}

/// Whether the entry `on_disk`, which a file system found when asked for `requested`, goes by
/// that name: the two differ in letter case at most, on macOS also in Unicode form. Anything else
/// is another name for it (a Windows 8.3 short name, a wider folding of the file system), under
/// which the user does not know the entry.
pub(super) fn same_file_name(requested: &[u8], on_disk: &[u8], platform: Platform) -> bool {
    folded(requested, platform) == folded(on_disk, platform)
}

/// Equal for exactly the names that [`same_file_name`] takes for one.
pub(super) fn folded(name: &[u8], platform: Platform) -> Vec<u8> {
    let mut folded = Vec::with_capacity(name.len());
    for chunk in name.utf8_chunks() {
        let valid = chunk.valid().chars();
        folded.extend(match platform {
            Platform::MacOs => lowercase(valid.collect::<String>().nfd()),
            Platform::Linux | Platform::Windows => lowercase(valid),
        });
        folded.extend_from_slice(chunk.invalid());
    }
    folded
}

/// Character by character, so a letter does not depend on its place in the word (Greek sigma).
fn lowercase(chars: impl Iterator<Item = char>) -> Vec<u8> {
    chars
        .flat_map(char::to_lowercase)
        .collect::<String>()
        .into_bytes()
}

/// A name that is safe to create in a folder of this device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalName {
    /// UTF-8 on Windows and macOS; any bytes on Linux.
    pub bytes: Vec<u8>,
    /// Whether it differs from the name on the server.
    pub changed: bool,
}

/// Why a name from the server gets no local name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameRefusal {
    /// Not one name inside a folder: empty, `.`, `..`, or with `/` or NUL.
    Invalid,
    /// Longer than the platform allows.
    TooLong,
}

/// The local name for the name `remote` of a file or folder on the server.
pub fn local_name(remote: &[u8], platform: Platform) -> Result<LocalName, NameRefusal> {
    if matches!(remote, b"" | b"." | b"..") || remote.iter().any(|b| matches!(b, b'/' | 0)) {
        return Err(NameRefusal::Invalid);
    }
    let windows = platform == Platform::Windows;
    let mut bytes = Vec::with_capacity(remote.len());
    for chunk in remote.utf8_chunks() {
        let valid: String = chunk
            .valid()
            .chars()
            .map(|c| match c {
                '<' | '>' | ':' | '"' | '\\' | '|' | '?' | '*' if windows => '_',
                // Embeddings, overrides and isolates make a name pose as another one. The
                // directional marks stay: right-to-left names use them.
                '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => '_',
                c if c.is_control() => '_',
                c => c,
            })
            .collect();
        bytes.extend_from_slice(valid.as_bytes());
        if chunk.invalid().is_empty() {
            continue;
        }
        if platform == Platform::Linux {
            bytes.extend_from_slice(chunk.invalid());
        } else {
            bytes.extend_from_slice("\u{fffd}".as_bytes());
        }
    }
    if windows {
        // Windows drops dots and spaces at the end, which would turn one name into another.
        let kept = bytes
            .iter()
            .rposition(|b| !matches!(b, b'.' | b' '))
            .map_or(0, |last| last + 1);
        bytes[kept..].fill(b'_');
        if is_device_name(&bytes) {
            bytes.insert(0, b'_');
        }
    }
    if platform.length(&bytes) > MAX_LOCAL_NAME_LEN {
        return Err(NameRefusal::TooLong);
    }
    let changed = bytes != remote;
    Ok(LocalName { bytes, changed })
}

/// Whether Windows opens a device instead of a file for this name: the part before the first dot,
/// without spaces at its end, is a reserved name.
fn is_device_name(name: &[u8]) -> bool {
    let stem = name.split(|b| *b == b'.').next().unwrap_or_default();
    let end = stem
        .iter()
        .rposition(|b| *b != b' ')
        .map_or(0, |last| last + 1);
    match stem[..end].to_ascii_uppercase().as_slice() {
        b"CON" | b"PRN" | b"AUX" | b"NUL" | b"CONIN$" | b"CONOUT$" => true,
        [b'C', b'O', b'M', number @ ..] | [b'L', b'P', b'T', number @ ..] => {
            matches!(number, [b'0'..=b'9'])
                || matches!(std::str::from_utf8(number), Ok("¹" | "²" | "³"))
        }
        _ => false,
    }
}

/// Names one job has given out, per target folder.
#[derive(Debug)]
pub struct NameClaims {
    platform: Platform,
    taken: HashSet<(u32, Vec<u8>)>,
    /// The next number to try, so that many equal names do not try the same numbers again.
    next: HashMap<Series, u64>,
}

/// Numbered names that differ only in their number, which has `digits` digits.
#[derive(Debug, PartialEq, Eq, Hash)]
struct Series {
    folder: u32,
    stem: Vec<u8>,
    extension: Vec<u8>,
    digits: u32,
}

impl NameClaims {
    pub fn new(platform: Platform) -> Self {
        Self {
            platform,
            taken: HashSet::new(),
            next: HashMap::new(),
        }
    }

    /// Takes `name`, a result of [`local_name`], in `folder` (any number the job uses for one
    /// target folder). If the job already has a name that means the same file there, the answer is
    /// `name` with ` (2)`, ` (3)`, … before its last extension.
    ///
    /// This compares names only; it cannot know every way in which a file system treats two names
    /// as one, nor what is in the folder already.
    pub fn claim(&mut self, folder: u32, name: Vec<u8>) -> Vec<u8> {
        let platform = self.platform;
        if self.taken.insert((folder, platform.key(&name))) {
            return name;
        }
        // A dot at the start does not begin an extension.
        let dot = match name.iter().rposition(|b| *b == b'.') {
            Some(dot) if dot > 0 => dot,
            _ => name.len(),
        };
        let mut digits = 1;
        loop {
            // The number with its space and parentheses.
            let room = MAX_LOCAL_NAME_LEN - (digits as usize + 3);
            let (stem, mut extension) = name.split_at(dot);
            let mut stem = shortened(
                stem,
                room.saturating_sub(platform.length(extension)),
                platform,
            );
            if stem.is_empty() {
                // The extension leaves no room: the number goes to the end.
                stem = shortened(&name, room, platform);
                extension = &[];
            }
            let end = 10_u64.pow(digits);
            let number = self
                .next
                .entry(Series {
                    folder,
                    stem: platform.key(stem),
                    extension: platform.key(extension),
                    digits,
                })
                .or_insert((end / 10).max(2));
            while *number < end {
                let numbered = [stem, format!(" ({number})").as_bytes(), extension].concat();
                *number += 1;
                if self.taken.insert((folder, platform.key(&numbered))) {
                    return numbered;
                }
            }
            digits += 1;
        }
    }
}

/// A start of `name` that is at most `max` long and does not end inside a UTF-8 character. It is
/// the longest such start if the name is UTF-8; stray continuation bytes can cost more of it than
/// needed.
fn shortened(name: &[u8], max: usize, platform: Platform) -> &[u8] {
    let mut end = name.len();
    while platform.length(&name[..end]) > max {
        // Back to where the last character starts. A character has at most three bytes after its
        // first; in bytes that are no UTF-8 one byte goes.
        let last = end - 1;
        end = (last.saturating_sub(3)..=last)
            .rev()
            .find(|&at| name[at] & 0xc0 != 0x80)
            .unwrap_or(last);
    }
    &name[..end]
}

/// A name for the temporary file of a transfer: `<name>.<16 hex>.fernjo-part`, with the name
/// shortened so that all of it is at most `max` bytes (`max` is at least the 29 bytes of the
/// ending). A name that Windows would take for a device, which shortening alone can produce, gets
/// `_` in front.
///
/// # Panics
///
/// If the operating system provides no random bytes.
pub fn temp_name(final_name: &[u8], max: usize) -> Vec<u8> {
    let mut random = [0; 8];
    getrandom::fill(&mut random).expect("the operating system provides random bytes");
    let ending = format!(".{:016x}.fernjo-part", u64::from_ne_bytes(random));
    let room = max.saturating_sub(ending.len());
    // Bytes are the strictest count: a name of 255 bytes has at most 255 UTF-16 units.
    let mut stem = shortened(final_name, room, Platform::Linux).to_vec();
    if is_device_name(&stem) {
        let rest = shortened(&stem, room.saturating_sub(1), Platform::Linux);
        stem = [b"_", rest].concat();
    }
    [stem.as_slice(), ending.as_bytes()].concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Platform; 3] = [Platform::Linux, Platform::Windows, Platform::MacOs];

    fn name(remote: &[u8], platform: Platform) -> Vec<u8> {
        local_name(remote, platform).unwrap().bytes
    }

    fn claim(claims: &mut NameClaims, folder: u32, name: &str) -> String {
        String::from_utf8(claims.claim(folder, name.as_bytes().to_vec())).unwrap()
    }

    #[test]
    fn names_that_leave_the_folder_are_refused() {
        for p in ALL {
            for n in [
                &b""[..],
                b".",
                b"..",
                b"../x",
                b"/etc/passwd",
                b"a/b",
                b"a\0b",
            ] {
                assert!(
                    matches!(local_name(n, p), Err(NameRefusal::Invalid)),
                    "{n:?} {p:?}"
                );
            }
        }
    }

    #[test]
    fn only_case_and_on_macos_unicode_form_keep_a_name() {
        for p in ALL {
            for (requested, on_disk) in [
                ("report.txt", "report.txt"),
                ("Report.TXT", "report.txt"),
                ("ÄPFEL", "äpfel"),
            ] {
                assert!(
                    same_file_name(requested.as_bytes(), on_disk.as_bytes(), p),
                    "{requested} {p:?}"
                );
            }
            // Short names, wider foldings and ignored characters are other names.
            for (requested, on_disk) in [
                ("REPORT~1.TXT", "report-2025-final.txt"),
                ("HOLIDA~1", "holiday-pictures"),
                ("stra\u{df}e", "STRASSE"),
                ("\u{17f}", "s"),
                ("\u{fb01}le", "file"),
                ("a\u{200c}b", "ab"),
                ("a.", "a"),
                ("a ", "a"),
            ] {
                assert!(
                    !same_file_name(requested.as_bytes(), on_disk.as_bytes(), p),
                    "{requested} {p:?}"
                );
            }
            assert!(!same_file_name(b"a\xff", b"a\xfe", p), "{p:?}");
            assert!(same_file_name(b"A\xff", b"a\xff", p), "{p:?}");
        }
        let (composed, decomposed) = ("\u{e9}".as_bytes(), "E\u{301}".as_bytes());
        assert!(same_file_name(composed, decomposed, Platform::MacOs));
        assert!(!same_file_name(composed, decomposed, Platform::Windows));
        assert!(!same_file_name(composed, decomposed, Platform::Linux));
    }

    #[test]
    fn ordinary_names_stay_as_they_are() {
        for p in ALL {
            for n in ["a", ".hidden", "a b.tar.gz", " x", "é 漢 😀", "~$x"] {
                let local = local_name(n.as_bytes(), p).unwrap();
                assert_eq!(local.bytes, n.as_bytes(), "{n:?} {p:?}");
                assert!(!local.changed, "{n:?} {p:?}");
            }
        }
    }

    #[test]
    fn windows_replaces_what_it_cannot_store() {
        for (remote, stored) in [
            ("C:\\x", "C__x"),
            ("a<>:\"|?*b", "a_______b"),
            ("..\\..\\x", ".._.._x"),
            ("end. ", "end__"),
            ("...", "___"),
            (".. ", "___"),
            (" . ", "___"),
        ] {
            let local = local_name(remote.as_bytes(), Platform::Windows).unwrap();
            assert_eq!(local.bytes, stored.as_bytes(), "{remote:?}");
            assert!(local.changed, "{remote:?}");
        }
        for p in [Platform::Linux, Platform::MacOs] {
            for n in ["C:\\x", "a<>:\"|?*b", "end. ", "...", "CON"] {
                assert_eq!(name(n.as_bytes(), p), n.as_bytes(), "{n:?} {p:?}");
            }
        }
    }

    #[test]
    fn windows_prefixes_device_names() {
        let mut devices: Vec<String> = [
            "CON",
            "con.txt",
            "CON .txt",
            "CON  .a",
            "LPT1.a.b",
            "COM¹",
            "conin$",
            "ConOut$.log",
            "PRN",
            "aux",
            "Nul.tar.gz",
        ]
        .map(String::from)
        .to_vec();
        for port in ["COM", "lpt"] {
            for number in "0123456789¹²³".chars() {
                devices.push(format!("{port}{number}"));
            }
        }
        for device in devices {
            let local = local_name(device.as_bytes(), Platform::Windows).unwrap();
            assert_eq!(local.bytes, format!("_{device}").as_bytes(), "{device:?}");
            assert!(local.changed);
        }
        for other in [
            "CONSOLE", "COM10", "COM", "LPT", "COM⁴", "CONIN", "_CON", " CON", "a.CON", ".CON",
        ] {
            assert_eq!(
                name(other.as_bytes(), Platform::Windows),
                other.as_bytes(),
                "{other:?}"
            );
        }
        // Replacements come first: these are no longer device names.
        assert_eq!(name(b"CON ", Platform::Windows), b"CON_");
        assert_eq!(name(b"NUL:", Platform::Windows), b"NUL_");
        // A control character before the dot is replaced, not trimmed.
        assert_eq!(name(b"CON\t.txt", Platform::Windows), b"CON_.txt");
    }

    #[test]
    fn control_characters_become_underscores() {
        for p in ALL {
            assert_eq!(name(b"a\x07\n", p), b"a__", "{p:?}");
            // DEL and the C1 controls.
            assert_eq!(name(b"a\x7f\xc2\x85\xc2\x9fb", p), b"a___b", "{p:?}");
            assert!(local_name(b"a\x1b", p).unwrap().changed);
        }
        // Also next to bytes that are not UTF-8.
        assert_eq!(name(b"\x01\xff\x02", Platform::Linux), b"_\xff_");
    }

    #[test]
    fn direction_overrides_become_underscores() {
        for p in ALL {
            for mark in [
                '\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}', '\u{202e}', '\u{2066}', '\u{2067}',
                '\u{2068}', '\u{2069}',
            ] {
                let local = local_name(format!("a{mark}b").as_bytes(), p).unwrap();
                assert_eq!(local.bytes, b"a_b", "U+{:04X} {p:?}", u32::from(mark));
                assert!(local.changed);
            }
            assert_eq!(
                name("invoice\u{202e}fdp.exe".as_bytes(), p),
                b"invoice_fdp.exe",
                "{p:?}"
            );
            assert_eq!(name("\u{2067}x".as_bytes(), p), b"_x", "{p:?}");
            // The directional marks belong to right-to-left names; so do the neighbours of the
            // replaced ranges.
            for kept in [
                "\u{5d0}\u{200f}.txt",
                "a\u{61c}\u{200e}\u{200f}b",
                "\u{2029}\u{202f}\u{2065}\u{206a}",
            ] {
                let local = local_name(kept.as_bytes(), p).unwrap();
                assert_eq!(local.bytes, kept.as_bytes(), "{kept:?} {p:?}");
                assert!(!local.changed);
            }
        }
        // A name that is not UTF-8 keeps its other bytes.
        let local = local_name(b"\xffa\xe2\x80\xaeb\xe2\x80\x8f\xfe", Platform::Linux).unwrap();
        assert_eq!(local.bytes, b"\xffa_b\xe2\x80\x8f\xfe");
        assert!(local.changed);
        // Also right after the bytes of a character that was cut off.
        assert_eq!(name(b"\xe2\x80\xe2\x81\xa7", Platform::Linux), b"\xe2\x80_");
    }

    #[test]
    fn only_linux_keeps_non_utf8_bytes() {
        let linux = local_name(b"a\xff", Platform::Linux).unwrap();
        assert_eq!(linux.bytes, b"a\xff");
        assert!(!linux.changed);
        for p in [Platform::Windows, Platform::MacOs] {
            let local = local_name(b"a\xff", p).unwrap();
            assert_eq!(local.bytes, "a\u{fffd}".as_bytes(), "{p:?}");
            assert!(local.changed);
            // An over-long encoding of `/` and an encoded surrogate never become characters.
            for n in [&b"a\xc0\xafb"[..], b"\xed\xa0\x80", b"\xe0\x80\xaf"] {
                let stored = String::from_utf8(name(n, p)).unwrap();
                assert!(!stored.contains(['/', '\\']), "{n:?} {p:?}");
                assert!(stored.contains('\u{fffd}'), "{n:?} {p:?}");
            }
        }
    }

    #[test]
    fn over_long_names_are_skipped() {
        for p in ALL {
            assert!(local_name(&[b'a'; 255], p).is_ok(), "{p:?}");
            assert_eq!(
                local_name(&[b'a'; 256], p),
                Err(NameRefusal::TooLong),
                "{p:?}"
            );
        }
        let accents = "é".repeat(200);
        for p in [Platform::Linux, Platform::MacOs] {
            assert_eq!(
                local_name(accents.as_bytes(), p),
                Err(NameRefusal::TooLong),
                "{p:?}"
            );
        }
        assert!(local_name(accents.as_bytes(), Platform::Windows).is_ok());
        // Windows counts UTF-16 units: this character takes two.
        let units = |count| "😀".repeat(count);
        assert!(local_name(units(127).as_bytes(), Platform::Windows).is_ok());
        assert_eq!(
            local_name(units(128).as_bytes(), Platform::Windows),
            Err(NameRefusal::TooLong)
        );
        // The limit holds for the name as stored: the prefix and U+FFFD can push it over.
        let device = format!("CON.{}", "a".repeat(251));
        assert_eq!(
            local_name(device.as_bytes(), Platform::Windows),
            Err(NameRefusal::TooLong)
        );
        assert_eq!(
            local_name(&[0xff; 86], Platform::MacOs),
            Err(NameRefusal::TooLong)
        );
        assert!(local_name(&[0xff; 85], Platform::MacOs).is_ok());
    }

    #[test]
    fn colliding_names_are_numbered() {
        let mut windows = NameClaims::new(Platform::Windows);
        assert_eq!(claim(&mut windows, 0, "A.txt"), "A.txt");
        assert_eq!(claim(&mut windows, 0, "a.txt"), "a (2).txt");
        assert_eq!(claim(&mut windows, 0, "a.TXT"), "a (3).TXT");
        // A name the job has given out counts, also one it made up itself.
        assert_eq!(claim(&mut windows, 0, "A (2).txt"), "A (2) (2).txt");
        assert_eq!(claim(&mut windows, 0, "b (2)"), "b (2)");
        assert_eq!(claim(&mut windows, 0, "b"), "b");
        assert_eq!(claim(&mut windows, 0, "B"), "B (3)");
        // The sigma at the end of a word is lowercased like any other.
        assert_eq!(claim(&mut windows, 0, "ΟΔΟΣ"), "ΟΔΟΣ");
        assert_eq!(claim(&mut windows, 0, "οδοσ"), "οδοσ (2)");

        let mut linux = NameClaims::new(Platform::Linux);
        assert_eq!(claim(&mut linux, 0, "A.txt"), "A.txt");
        assert_eq!(claim(&mut linux, 0, "a.txt"), "a.txt");
        assert_eq!(linux.claim(0, b"a\xfe".to_vec()), b"a\xfe");
        assert_eq!(linux.claim(0, b"a\xff".to_vec()), b"a\xff");
        assert_eq!(linux.claim(0, b"a\xff".to_vec()), b"a\xff (2)");

        let (nfc, nfd) = ("caf\u{e9}.txt", "CAFE\u{301}.txt");
        let mut mac = NameClaims::new(Platform::MacOs);
        assert_eq!(claim(&mut mac, 0, nfc), nfc);
        assert_eq!(claim(&mut mac, 0, nfd), "CAFE\u{301} (2).txt");
        for p in [Platform::Linux, Platform::Windows] {
            let mut claims = NameClaims::new(p);
            assert_eq!(claim(&mut claims, 0, "caf\u{e9}"), "caf\u{e9}");
            assert_eq!(claim(&mut claims, 0, "cafe\u{301}"), "cafe\u{301}");
        }

        for p in ALL {
            let mut claims = NameClaims::new(p);
            assert_eq!(claim(&mut claims, 1, "a.tar.gz"), "a.tar.gz");
            assert_eq!(claim(&mut claims, 1, "a.tar.gz"), "a.tar (2).gz");
            assert_eq!(claim(&mut claims, 1, "a.tar.gz"), "a.tar (3).gz");
            assert_eq!(claim(&mut claims, 2, "a.tar.gz"), "a.tar.gz");
            assert_eq!(claim(&mut claims, 1, ".profile"), ".profile");
            assert_eq!(claim(&mut claims, 1, ".profile"), ".profile (2)");
        }
    }

    #[test]
    fn numbered_names_fit_the_limit() {
        for p in ALL {
            let mut claims = NameClaims::new(p);
            let long = format!("{}.txt", "a".repeat(251));
            assert_eq!(claim(&mut claims, 0, &long), long);
            for number in 2..=11 {
                let kept = 251 - format!(" ({number})").len();
                assert_eq!(
                    claim(&mut claims, 0, &long),
                    format!("{} ({number}).txt", "a".repeat(kept)),
                    "{p:?}"
                );
            }
            // No room for any stem before the extension: the number goes to the end.
            let extension = format!("a.{}", "x".repeat(253));
            claim(&mut claims, 0, &extension);
            assert_eq!(
                claim(&mut claims, 0, &extension),
                format!("a.{} (2)", "x".repeat(249)),
                "{p:?}"
            );
        }
        // Never inside a character: 251 bytes are left, an odd one does not fit by halves.
        let accents = format!("{}a", "é".repeat(127));
        let mut linux = NameClaims::new(Platform::Linux);
        claim(&mut linux, 0, &accents);
        assert_eq!(
            claim(&mut linux, 0, &accents),
            format!("{} (2)", "é".repeat(125))
        );
        // The same for a surrogate pair on Windows.
        let faces = format!("{}a", "😀".repeat(127));
        let mut windows = NameClaims::new(Platform::Windows);
        claim(&mut windows, 0, &faces);
        assert_eq!(
            claim(&mut windows, 0, &faces),
            format!("{} (2)", "😀".repeat(125))
        );
    }

    #[test]
    fn long_names_that_shorten_alike_stay_distinct() {
        let mut claims = NameClaims::new(Platform::Windows);
        let mut given = std::collections::HashSet::new();
        for i in 0..200 {
            let long = format!("{}{i:03}", "a".repeat(252));
            for _ in 0..2 {
                let stored = claim(&mut claims, 0, &long);
                assert!(stored.len() <= 255);
                assert!(given.insert(stored));
            }
        }
    }

    #[test]
    fn temp_names_fit_and_do_not_repeat() {
        let long = [b'a'; 255];
        let first = temp_name(&long, 255);
        assert_eq!(first.len(), 255);
        assert!(first.starts_with(&[b'a'; 226]));
        assert!(first.ends_with(b".fernjo-part"));
        assert_ne!(first, temp_name(&long, 255));

        let short = String::from_utf8(temp_name(b"a.txt", 255)).unwrap();
        let hex = short
            .strip_prefix("a.txt.")
            .and_then(|rest| rest.strip_suffix(".fernjo-part"))
            .unwrap();
        assert_eq!(hex.len(), 16);
        assert!(hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));

        // 226 bytes are left, an odd one does not fit by halves.
        let accents = format!("a{}", "é".repeat(120));
        let shortened = String::from_utf8(temp_name(accents.as_bytes(), 255)).unwrap();
        assert!(shortened.starts_with(&format!("a{}.", "é".repeat(112))));
        assert_eq!(shortened.len(), 254);
        // Bytes that are no UTF-8 are cut where the room ends.
        assert_eq!(temp_name(&[0x80; 255], 255).len(), 255);
    }

    #[test]
    fn temp_names_are_never_device_names() {
        for device in ["CON", "NUL", "COM1", "lpt¹"] {
            for last in ["x", "é", "😀"] {
                // The room of 226 bytes ends right before the last character.
                let remote = format!("{device}{}{last}", " ".repeat(226 - device.len()));
                let local = local_name(remote.as_bytes(), Platform::Windows).unwrap();
                assert!(!local.changed, "{device} {last}");
                let temp = temp_name(&local.bytes, 255);
                assert!(!is_device_name(&temp), "{device} {last}");
                assert!(temp.starts_with(format!("_{device} ").as_bytes()));
                assert_eq!(temp.len(), 255);
            }
        }
        // Also without shortening: an upload takes names as they are.
        for device in ["CON", "nul.txt"] {
            let temp = temp_name(device.as_bytes(), 255);
            assert!(temp.starts_with(format!("_{device}.").as_bytes()));
        }
    }

    #[test]
    fn current_platform_matches_the_build() {
        let expected = match std::env::consts::OS {
            "windows" => Platform::Windows,
            "macos" => Platform::MacOs,
            _ => Platform::Linux,
        };
        assert_eq!(Platform::current(), expected);
    }
}
