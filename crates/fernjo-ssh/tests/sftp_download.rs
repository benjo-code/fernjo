//! Download against the in-process fake server into a temporary folder (runs everywhere, CI
//! included). The server is untrusted: nothing may be written outside the chosen folder, nothing
//! replaced without an answer, and no partial file may stay.

mod sftp_support;

use std::collections::BTreeMap;
use std::fs;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use fernjo_ssh::sftp::{
    Cancel, Ending, JobHooks, Outcome, Overwrite, OverwriteQuestion, Platform, Progress,
    RemotePath, SftpClient, SftpError, SftpOptions, download, local_name,
};
use sftp_support::{Behaviour, Control, Fake, Hooks, Op, generated_byte, start};
use tempfile::TempDir;
use tokio::time::{sleep, timeout};

const WAIT: Duration = Duration::from_secs(120);
const MIB: u64 = 1024 * 1024;

fn path(bytes: &str) -> RemotePath {
    RemotePath::new(bytes.as_bytes().to_vec()).unwrap()
}

fn short() -> SftpOptions {
    SftpOptions {
        request_timeout: Duration::from_secs(5),
        ..SftpOptions::default()
    }
}

async fn run<H: JobHooks>(
    client: &SftpClient,
    sources: &[&str],
    target: &Path,
    hooks: &H,
) -> Outcome {
    let sources: Vec<_> = sources.iter().map(|s| path(s)).collect();
    timeout(WAIT, download(client, &sources, target, hooks))
        .await
        .expect("the job ends")
}

fn generated(len: u64) -> Vec<u8> {
    (0..len).map(generated_byte).collect()
}

/// A folder to download into, inside another one that must stay as it is.
fn folders() -> (TempDir, PathBuf) {
    let outer = tempfile::tempdir().unwrap();
    let target = outer.path().join("target");
    fs::create_dir(&target).unwrap();
    (outer, target)
}

/// Everything below `folder`, by path with `/`: a file with its bytes, a folder or link with `None`.
/// Links are not followed.
fn tree(folder: &Path) -> BTreeMap<String, Option<Vec<u8>>> {
    fn add(root: &Path, folder: &Path, found: &mut BTreeMap<String, Option<Vec<u8>>>) {
        for entry in fs::read_dir(folder).unwrap() {
            let entry = entry.unwrap();
            let at = entry.path();
            let name = at.strip_prefix(root).unwrap().to_string_lossy();
            let name = name.replace(std::path::MAIN_SEPARATOR, "/");
            // A temporary file may go away while it is looked at.
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let bytes = match kind.is_file().then(|| fs::read(&at)) {
                Some(Ok(bytes)) => Some(bytes),
                Some(Err(_)) => continue,
                None => None,
            };
            found.insert(name, bytes);
            if kind.is_dir() {
                add(root, &at, found);
            }
        }
    }
    let mut found = BTreeMap::new();
    add(folder, folder, &mut found);
    found
}

fn expected(entries: &[(&str, Option<&[u8]>)]) -> BTreeMap<String, Option<Vec<u8>>> {
    entries
        .iter()
        .map(|(name, bytes)| ((*name).to_owned(), bytes.map(<[u8]>::to_vec)))
        .collect()
}

fn has_part(folder: &Path) -> bool {
    tree(folder)
        .keys()
        .any(|name| name.contains(".fernjo-part"))
}

fn done_without_report(outcome: &Outcome) {
    assert_eq!(outcome.ending, Ending::Done);
    assert_eq!(outcome.report.lines, Vec::<String>::new());
    assert_eq!(outcome.report.more, 0);
}

/// One report line per expected pair: it starts with the remote path and holds the text.
fn assert_lines(outcome: &Outcome, expected: &[(&str, &str)]) {
    let lines = &outcome.report.lines;
    assert_eq!(lines.len(), expected.len(), "{lines:#?}");
    for (start, text) in expected {
        let found = lines
            .iter()
            .any(|line| line.starts_with(&format!("{start}: ")) && line.contains(text));
        assert!(found, "{start} / {text}: {lines:#?}");
    }
}

/// Waits until `done`; for what a task of its own finishes.
async fn eventually(what: &str, done: impl Fn() -> bool) {
    timeout(Duration::from_secs(20), async {
        while !done() {
            sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("never: {what}"));
}

async fn handles_closed(control: &Control) {
    eventually("every handle closed", || control.open_handles() == 0).await;
}

/// Hooks that run `act` once, at the first progress report with bytes.
fn on_first_bytes(hooks: Hooks, act: impl Fn() + Send + Sync + 'static) -> Hooks {
    let acted = std::sync::atomic::AtomicBool::new(false);
    hooks.on_progress(move |progress| {
        if progress.bytes_done > 0 && !acted.swap(true, std::sync::atomic::Ordering::SeqCst) {
            act();
        }
    })
}

#[tokio::test]
async fn downloads_a_tree_byte_for_byte() {
    let fake = Fake::new()
        .file("/d/src/a", b"alpha".to_vec())
        .generated("/d/src/big", MIB)
        .file("/d/src/empty", Vec::new())
        .file("/d/src/sub/deeper/b", b"beta".to_vec())
        .dir("/d/src/nothing")
        .generated("/d/one", 3 * 32 * 1024);
    let (client, control) = start(fake, short()).await;
    let (_outer, target) = folders();
    let hooks = Arc::new(Hooks::new());

    // Spawned: a job's future has to be `Send`.
    let job = tokio::spawn({
        let (client, hooks, target) = (client.clone(), hooks.clone(), target.clone());
        async move {
            let sources = [path("/d/src"), path("/d/one")];
            download(&client, &sources, &target, &*hooks).await
        }
    });
    let outcome = timeout(WAIT, job).await.expect("the job ends").unwrap();

    done_without_report(&outcome);
    let (big, one) = (generated(MIB), generated(3 * 32 * 1024));
    assert!(
        tree(&target)
            == expected(&[
                ("one", Some(&one)),
                ("src", None),
                ("src/a", Some(b"alpha")),
                ("src/big", Some(&big)),
                ("src/empty", Some(b"")),
                ("src/nothing", None),
                ("src/sub", None),
                ("src/sub/deeper", None),
                ("src/sub/deeper/b", Some(b"beta")),
            ]),
        "{:?}",
        tree(&target).keys()
    );
    let total = 5 + MIB + 4 + 3 * 32 * 1024;
    let progressed = hooks.progressed();
    let last = progressed.last().expect("progress was reported");
    assert_eq!((last.files_done, last.files_total), (5, 5));
    assert_eq!((last.bytes_done, last.bytes_total), (total, total));
    assert!(progressed.iter().any(|p| p.current == "big"));
    assert!(
        progressed
            .windows(2)
            .all(|two| two[0].bytes_done <= two[1].bytes_done)
    );
    assert_eq!(hooks.questions(), []);
    handles_closed(&control).await;
}

#[tokio::test]
async fn short_replies_are_completed() {
    let fake = Fake::new()
        .generated("/d/a", 100_000)
        .file("/d/b", b"beta".to_vec())
        .behaviour(Behaviour::ShortReads(1000));
    let (client, _control) = start(fake, short()).await;
    let (_outer, target) = folders();

    let outcome = run(&client, &["/d/a", "/d/b"], &target, &Hooks::new()).await;

    done_without_report(&outcome);
    assert!(fs::read(target.join("a")).unwrap() == generated(100_000));
    assert_eq!(fs::read(target.join("b")).unwrap(), b"beta");
}

#[tokio::test]
async fn entries_without_a_type_are_downloaded() {
    let fake = Fake::new()
        .file("/d/src/a", b"1".to_vec())
        .file("/d/src/sub/b", b"2".to_vec())
        .file("/d/one", b"3".to_vec())
        .behaviour(Behaviour::UntypedListing);
    let (client, _control) = start(fake, short()).await;
    let (_outer, target) = folders();

    let outcome = run(&client, &["/d/src", "/d/one"], &target, &Hooks::new()).await;

    done_without_report(&outcome);
    assert_eq!(
        tree(&target),
        expected(&[
            ("one", Some(b"3")),
            ("src", None),
            ("src/a", Some(b"1")),
            ("src/sub", None),
            ("src/sub/b", Some(b"2")),
        ])
    );
}

#[tokio::test]
async fn hostile_names_stay_inside_the_target() {
    let long = "n".repeat(300);
    let names: [&str; 6] = ["../x", "/etc/x", "C:\\x", "CON", "a\u{7}", &long];
    let mut fake = Fake::new().dir("/d").behaviour(Behaviour::Entries(
        names
            .iter()
            .map(|name| (name.as_bytes().to_vec(), 0o100644))
            .collect(),
    ));
    for name in &names[2..] {
        fake = fake.file(format!("/d/{name}"), name.as_bytes().to_vec());
    }
    let (client, _control) = start(fake, short()).await;
    let (outer, target) = folders();

    let outcome = run(&client, &["/d"], &target, &Hooks::new()).await;

    assert_eq!(outcome.ending, Ending::Done);
    let mut wanted = expected(&[("target", None), ("target/d", None)]);
    let mut changed = 0;
    for name in &names[2..5] {
        let local = local_name(name.as_bytes(), Platform::current()).unwrap();
        changed += usize::from(local.changed);
        let local = String::from_utf8(local.bytes).unwrap();
        wanted.insert(format!("target/d/{local}"), Some(name.as_bytes().to_vec()));
    }
    assert_eq!(tree(outer.path()), wanted);
    let report = outcome.report.lines.join("\n");
    for refused in ["../x", "/etc/x", &"n".repeat(100)] {
        assert!(report.contains(refused), "{refused}: {report}");
    }
    assert!(report.contains("too long"), "{report}");
    assert_eq!(
        report.matches("saved as").count(),
        changed,
        "every changed name is told: {report}"
    );
    assert_eq!(outcome.report.lines.len(), 3 + changed, "{report}");
    assert!(!Path::new("/etc/x").exists());
}

#[tokio::test]
async fn links_and_special_files_are_skipped_and_reported() {
    let fake = Fake::new()
        .file("/keep/secret", b"secret".to_vec())
        .link("/d/link", "/keep/secret")
        .special("/d/socket")
        .file("/d/src/a", b"1".to_vec())
        .link("/d/src/folder-link", "/keep")
        .special("/d/src/pipe");
    let (client, control) = start(fake, short()).await;
    let (_outer, target) = folders();

    let sources = ["/d/link", "/d/socket", "/d/src"];
    let outcome = run(&client, &sources, &target, &Hooks::new()).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert_eq!(
        tree(&target),
        expected(&[("src", None), ("src/a", Some(b"1"))])
    );
    assert_lines(
        &outcome,
        &[
            ("/d/link", "links are not followed"),
            ("/d/socket", "not a file or folder"),
            ("/d/src/folder-link", "links are not followed"),
            ("/d/src/pipe", "not a file or folder"),
        ],
    );
    handles_closed(&control).await;
}

#[tokio::test]
async fn a_listing_that_follows_links_does_not_make_download_follow_them() {
    let fake = Fake::new()
        .file("/keep/secret", b"secret".to_vec())
        .file("/d/src/a", b"1".to_vec())
        .link("/d/src/file-link", "/keep/secret")
        .link("/d/src/folder-link", "/keep")
        .behaviour(Behaviour::FollowingListing);
    let (client, _control) = start(fake, short()).await;
    let (_outer, target) = folders();

    let outcome = run(&client, &["/d/src"], &target, &Hooks::new()).await;

    assert_eq!(
        tree(&target),
        expected(&[("src", None), ("src/a", Some(b"1"))])
    );
    assert_lines(
        &outcome,
        &[
            ("/d/src/file-link", "links are not followed"),
            ("/d/src/folder-link", "links are not followed"),
        ],
    );
}

#[tokio::test]
async fn a_refused_item_is_reported_and_the_job_goes_on() {
    let fake = Fake::new()
        .file("/d/a", b"1".to_vec())
        .file("/d/b", b"2".to_vec())
        .behaviour(Behaviour::Refuse(b"/d/a".to_vec()));
    let (client, _control) = start(fake, short()).await;
    let (_outer, target) = folders();

    let outcome = run(&client, &["/d/a", "/d/b"], &target, &Hooks::new()).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert_eq!(tree(&target), expected(&[("b", Some(b"2"))]));
    let denied = SftpError::PermissionDenied.to_string();
    assert_lines(&outcome, &[("/d/a", &denied)]);
}

#[cfg(unix)]
#[tokio::test]
async fn an_existing_local_link_is_never_written_through() {
    use std::os::unix::fs::symlink;

    let fake = Fake::new()
        .file("/s/folder/x", b"server".to_vec())
        .file("/s/file", b"server".to_vec())
        .file("/s/dangling", b"server".to_vec())
        .file("/s/deep/inner/x", b"server".to_vec())
        .file("/s/ok", b"server".to_vec());
    let (client, _control) = start(fake, short()).await;
    let (outer, target) = folders();
    let outside = outer.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("file"), b"mine").unwrap();
    fs::create_dir(target.join("deep")).unwrap();
    symlink(&outside, target.join("folder")).unwrap();
    symlink(outside.join("file"), target.join("file")).unwrap();
    symlink(outside.join("gone"), target.join("dangling")).unwrap();
    symlink(&outside, target.join("deep/inner")).unwrap();
    let hooks = Hooks::new().answers([Overwrite::ReplaceAll]);

    let sources = ["/s/folder", "/s/file", "/s/dangling", "/s/deep", "/s/ok"];
    let outcome = run(&client, &sources, &target, &hooks).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert_eq!(tree(&outside), expected(&[("file", Some(b"mine"))]));
    assert_eq!(fs::read(target.join("ok")).unwrap(), b"server");
    for link in ["folder", "file", "dangling", "deep/inner"] {
        let kind = fs::symlink_metadata(target.join(link)).unwrap();
        assert!(kind.file_type().is_symlink(), "{link}");
    }
    assert_eq!(hooks.questions(), []);
    assert_lines(
        &outcome,
        &[
            ("/s/folder", "link"),
            ("/s/file", "link"),
            ("/s/dangling", "link"),
            ("/s/deep/inner", "link"),
        ],
    );
    assert!(!has_part(&target));
}

/// The folder the user chose may itself be reached through a link.
#[cfg(unix)]
#[tokio::test]
async fn the_chosen_folder_may_be_a_link() {
    let fake = Fake::new().file("/s/a", b"server".to_vec());
    let (client, _control) = start(fake, short()).await;
    let (outer, target) = folders();
    let chosen = outer.path().join("chosen");
    std::os::unix::fs::symlink(&target, &chosen).unwrap();

    done_without_report(&run(&client, &["/s/a"], &chosen, &Hooks::new()).await);

    assert_eq!(fs::read(target.join("a")).unwrap(), b"server");
}

#[cfg(unix)]
#[tokio::test]
async fn a_link_that_appears_during_a_transfer_is_not_replaced() {
    let fake = Fake::new().generated("/s/a", MIB);
    let (client, _control) = start(fake, short()).await;
    let (outer, target) = folders();
    let mine = outer.path().join("mine");
    fs::write(&mine, b"mine").unwrap();
    let hooks = on_first_bytes(Hooks::new().answers([Overwrite::ReplaceAll]), {
        let (mine, at) = (mine.clone(), target.join("a"));
        move || std::os::unix::fs::symlink(&mine, &at).unwrap()
    });

    let outcome = run(&client, &["/s/a"], &target, &hooks).await;

    assert_eq!(fs::read(&mine).unwrap(), b"mine");
    assert!(
        fs::symlink_metadata(target.join("a"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_lines(&outcome, &[("/s/a", "link")]);
    assert!(!has_part(&target));
}

#[cfg(unix)]
#[tokio::test]
async fn a_folder_swapped_for_a_link_during_a_transfer_is_not_followed() {
    let fake = Fake::new().generated("/s/d/a", MIB);
    let (client, _control) = start(fake, short()).await;
    let (outer, target) = folders();
    let outside = outer.path().join("outside");
    fs::create_dir(&outside).unwrap();
    let hooks = on_first_bytes(Hooks::new(), {
        let (outside, folder) = (outside.clone(), target.join("d"));
        let aside = outer.path().join("aside");
        move || {
            fs::rename(&folder, &aside).unwrap();
            std::os::unix::fs::symlink(&outside, &folder).unwrap();
        }
    });

    let outcome = run(&client, &["/s/d"], &target, &hooks).await;

    assert_eq!(tree(&outside), expected(&[]));
    assert_lines(&outcome, &[("/s/d/a", "link")]);
}

/// Swaps the folder it asks in for a link, then answers "replace".
#[cfg(unix)]
struct Swapper {
    cancel: Cancel,
    folder: PathBuf,
    outside: PathBuf,
    wrote_outside: std::sync::atomic::AtomicBool,
}

#[cfg(unix)]
impl JobHooks for Swapper {
    fn progress(&self, _: &Progress) {
        if fs::read_dir(&self.outside).unwrap().next().is_some() {
            self.wrote_outside
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    fn ask_overwrite(&self, _: OverwriteQuestion) -> impl Future<Output = Overwrite> + Send {
        fs::rename(&self.folder, self.folder.with_extension("aside")).unwrap();
        std::os::unix::fs::symlink(&self.outside, &self.folder).unwrap();
        std::future::ready(Overwrite::Replace)
    }

    fn cancel(&self) -> &Cancel {
        &self.cancel
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_folder_swapped_while_a_question_is_open_gets_nothing() {
    let fake = Fake::new().generated("/s/d/a", MIB);
    let (client, _control) = start(fake, short()).await;
    let (outer, target) = folders();
    fs::create_dir(target.join("d")).unwrap();
    fs::write(target.join("d/a"), b"old").unwrap();
    let outside = outer.path().join("outside");
    fs::create_dir(&outside).unwrap();
    let hooks = Swapper {
        cancel: Cancel::default(),
        folder: target.join("d"),
        outside: outside.clone(),
        wrote_outside: false.into(),
    };

    let outcome = run(&client, &["/s/d"], &target, &hooks).await;

    assert!(!hooks.wrote_outside.into_inner());
    assert_eq!(tree(&outside), expected(&[]));
    assert_eq!(fs::read(target.join("d.aside/a")).unwrap(), b"old");
    assert_lines(&outcome, &[("/s/d/a", "link")]);
}

/// The permission bits of what is at `path`, setuid, setgid and sticky included.
#[cfg(unix)]
fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    fs::symlink_metadata(path).unwrap().permissions().mode() & 0o7777
}

#[cfg(unix)]
fn set_mode(path: &Path, bits: u32) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(bits)).unwrap();
}

/// Hooks that note the mode of the temporary file at every progress report with bytes, and run
/// `act` once, at the first of them.
#[cfg(unix)]
fn watching_temp(
    hooks: Hooks,
    folder: &Path,
    act: impl Fn() + Send + Sync + 'static,
) -> (Hooks, Arc<std::sync::Mutex<Vec<u32>>>) {
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let folder = folder.to_path_buf();
    let acted = std::sync::atomic::AtomicBool::new(false);
    let hooks = hooks.on_progress({
        let seen = seen.clone();
        move |progress| {
            if progress.bytes_done == 0 {
                return;
            }
            for entry in fs::read_dir(&folder).unwrap() {
                let at = entry.unwrap().path();
                if at.to_string_lossy().ends_with(".fernjo-part") {
                    seen.lock().unwrap().push(mode(&at));
                }
            }
            if !acted.swap(true, std::sync::atomic::Ordering::SeqCst) {
                act();
            }
        }
    });
    (hooks, seen)
}

/// The temporary file was seen, and nobody but its owner could ever read or write it, nor run it.
#[cfg(unix)]
fn assert_private(seen: &std::sync::Mutex<Vec<u32>>) {
    let seen = seen.lock().unwrap();
    assert!(!seen.is_empty(), "the temporary file was seen");
    assert!(
        seen.iter().all(|mode| mode & !0o600 == 0),
        "modes while written: {seen:?}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_replaced_file_keeps_its_permissions() {
    // The old mode and the new one: setuid, setgid and sticky are never carried over.
    for (old, kept) in [
        (0o600, 0o600),
        (0o755, 0o755),
        (0o640, 0o640),
        (0o400, 0o400),
        // Wider than a new file gets.
        (0o666, 0o666),
        (0o4755, 0o755),
        (0o2750, 0o750),
        (0o1700, 0o700),
    ] {
        let fake = Fake::new().generated("/s/a", MIB);
        let (client, _control) = start(fake, short()).await;
        let (_outer, target) = folders();
        let at = target.join("a");
        fs::write(&at, b"old").unwrap();
        set_mode(&at, old);
        let hooks = Hooks::new().answers([Overwrite::Replace]);
        let (hooks, seen) = watching_temp(hooks, &target, || {});

        done_without_report(&run(&client, &["/s/a"], &target, &hooks).await);

        assert!(fs::read(&at).unwrap() == generated(MIB), "{old:o}");
        assert_eq!(mode(&at), kept, "{old:o}");
        assert_private(&seen);
    }
}

/// The bits are those of the file that is replaced, as they are at that moment.
#[cfg(unix)]
#[tokio::test]
async fn permissions_changed_during_a_transfer_are_kept() {
    let fake = Fake::new().generated("/s/a", MIB);
    let (client, _control) = start(fake, short()).await;
    let (_outer, target) = folders();
    let at = target.join("a");
    fs::write(&at, b"old").unwrap();
    set_mode(&at, 0o644);
    let hooks = Hooks::new().answers([Overwrite::Replace]);
    let (hooks, _seen) = watching_temp(hooks, &target, {
        let at = at.clone();
        move || set_mode(&at, 0o600)
    });

    done_without_report(&run(&client, &["/s/a"], &target, &hooks).await);

    assert_eq!(mode(&at), 0o600);
}

#[cfg(unix)]
#[tokio::test]
async fn a_new_file_gets_the_usual_permissions() {
    let fake = Fake::new().generated("/s/a", MIB);
    let (client, _control) = start(fake, short()).await;
    let (_outer, target) = folders();
    let (hooks, seen) = watching_temp(Hooks::new(), &target, || {});

    done_without_report(&run(&client, &["/s/a"], &target, &hooks).await);

    // What any program's new file gets here.
    let usual = target.join("usual");
    fs::write(&usual, b"").unwrap();
    assert_eq!(mode(&target.join("a")), mode(&usual));
    assert_private(&seen);
}

#[cfg(unix)]
#[tokio::test]
async fn a_private_file_that_appears_during_a_transfer_stays_private() {
    let fake = Fake::new().generated("/s/a", MIB);
    let (client, _control) = start(fake, short()).await;
    let (_outer, target) = folders();
    let at = target.join("a");
    let hooks = Hooks::new().answers([Overwrite::Replace]);
    let (hooks, seen) = watching_temp(hooks, &target, {
        let at = at.clone();
        move || {
            fs::write(&at, b"private").unwrap();
            set_mode(&at, 0o600);
        }
    });

    done_without_report(&run(&client, &["/s/a"], &target, &hooks).await);

    assert_eq!(hooks.questions().len(), 1);
    assert!(fs::read(&at).unwrap() == generated(MIB));
    assert_eq!(mode(&at), 0o600);
    assert_private(&seen);
}

/// Puts another file in place every time it is asked about the one there, and answers "replace".
#[cfg(unix)]
struct Fickle {
    cancel: Cancel,
    at: PathBuf,
    spare: PathBuf,
    asked: std::sync::atomic::AtomicUsize,
}

#[cfg(unix)]
impl JobHooks for Fickle {
    fn progress(&self, _: &Progress) {}

    fn ask_overwrite(&self, _: OverwriteQuestion) -> impl Future<Output = Overwrite> + Send {
        self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        fs::write(&self.spare, b"another").unwrap();
        fs::rename(&self.spare, &self.at).unwrap();
        std::future::ready(Overwrite::Replace)
    }

    fn cancel(&self) -> &Cancel {
        &self.cancel
    }
}

/// No question is asked whose answer could not count any more.
#[cfg(unix)]
#[tokio::test]
async fn a_target_that_keeps_changing_fails_the_item() {
    let (client, _control) = start(two_files(), short()).await;
    let (outer, target) = folders();
    fs::write(target.join("a"), b"old").unwrap();
    let hooks = Fickle {
        cancel: Cancel::default(),
        at: target.join("a"),
        spare: outer.path().join("spare"),
        asked: 0.into(),
    };

    let outcome = run(&client, &["/s/a"], &target, &hooks).await;

    assert_lines(&outcome, &[("/s/a", "kept changing")]);
    assert_eq!(hooks.asked.into_inner(), 3);
    assert_eq!(tree(&target), expected(&[("a", Some(b"another"))]));
}

fn two_files() -> Fake {
    Fake::new()
        .file("/s/a", b"new a".to_vec())
        .file("/s/b", b"new b".to_vec())
}

#[tokio::test]
async fn existing_files_ask_first() {
    use Overwrite::{Replace, ReplaceAll, Skip, SkipAll};
    for (answers, a, b, asked) in [
        (vec![Skip, Replace], "old a", "new b", 2),
        (vec![Replace, Skip], "new a", "old b", 2),
        (vec![ReplaceAll], "new a", "new b", 1),
        (vec![SkipAll], "old a", "old b", 1),
        (vec![Skip, ReplaceAll], "old a", "new b", 2),
    ] {
        let (client, _control) = start(two_files(), short()).await;
        let (_outer, target) = folders();
        fs::write(target.join("a"), b"old a").unwrap();
        fs::write(target.join("b"), b"old b").unwrap();
        let hooks = Hooks::new().answers(answers.clone());

        let outcome = run(&client, &["/s/a", "/s/b"], &target, &hooks).await;

        assert_eq!(outcome.ending, Ending::Done, "{answers:?}");
        assert_eq!(
            tree(&target),
            expected(&[("a", Some(a.as_bytes())), ("b", Some(b.as_bytes()))]),
            "{answers:?}"
        );
        let questions = hooks.questions();
        assert_eq!(questions.len(), asked, "{answers:?}");
        assert_eq!(questions[0], ("a".to_owned(), false));
        // What was skipped is told.
        let skipped = [a, b].iter().filter(|t| t.starts_with("old")).count();
        assert_eq!(outcome.report.lines.len(), skipped, "{answers:?}");
        assert!(outcome.report.lines.iter().all(|l| l.contains("Skipped")));
    }
}

#[tokio::test]
async fn cancel_as_an_answer_ends_the_job() {
    let (client, _control) = start(two_files(), short()).await;
    let (_outer, target) = folders();
    fs::write(target.join("a"), b"old a").unwrap();
    let hooks = Hooks::new().answers([Overwrite::Cancel]);

    let outcome = run(&client, &["/s/a", "/s/b"], &target, &hooks).await;

    assert_eq!(outcome.ending, Ending::Cancelled);
    assert_eq!(tree(&target), expected(&[("a", Some(b"old a"))]));
}

/// Never answers.
#[derive(Default)]
struct Silent {
    cancel: Cancel,
}

impl JobHooks for Silent {
    fn progress(&self, _: &Progress) {}

    fn ask_overwrite(&self, _: OverwriteQuestion) -> impl Future<Output = Overwrite> + Send {
        let cancel = self.cancel.clone();
        tokio::spawn(async move {
            sleep(Duration::from_millis(100)).await;
            cancel.cancel();
        });
        std::future::pending()
    }

    fn cancel(&self) -> &Cancel {
        &self.cancel
    }
}

#[tokio::test]
async fn cancel_ends_a_job_with_an_open_question() {
    let (client, control) = start(two_files(), short()).await;
    let (_outer, target) = folders();
    fs::write(target.join("a"), b"old a").unwrap();

    let outcome = run(&client, &["/s/a", "/s/b"], &target, &Silent::default()).await;

    assert_eq!(outcome.ending, Ending::Cancelled);
    assert_eq!(tree(&target), expected(&[("a", Some(b"old a"))]));
    handles_closed(&control).await;
}

#[tokio::test]
async fn a_file_that_appears_during_a_transfer_asks() {
    for (answer, kept) in [(Overwrite::Skip, true), (Overwrite::Replace, false)] {
        let fake = Fake::new().generated("/s/a", MIB);
        let (client, _control) = start(fake, short()).await;
        let (_outer, target) = folders();
        let at = target.join("a");
        let hooks = on_first_bytes(Hooks::new().answers([answer]), move || {
            fs::write(&at, b"appeared").unwrap();
        });

        let outcome = run(&client, &["/s/a"], &target, &hooks).await;

        assert_eq!(outcome.ending, Ending::Done);
        assert_eq!(hooks.questions().len(), 1, "{answer:?}");
        let now = if kept {
            b"appeared".to_vec()
        } else {
            generated(MIB)
        };
        assert!(fs::read(target.join("a")).unwrap() == now, "{answer:?}");
        assert!(!has_part(&target), "{answer:?}");
    }
}

/// "Replace" holds for the file that was there when it was asked.
#[cfg(unix)]
#[tokio::test]
async fn another_file_put_in_place_during_a_transfer_asks_again() {
    let fake = Fake::new().generated("/s/a", MIB);
    let (client, _control) = start(fake, short()).await;
    let (outer, target) = folders();
    fs::write(target.join("a"), b"old").unwrap();
    let other = outer.path().join("other");
    fs::write(&other, b"other").unwrap();
    let hooks = Hooks::new().answers([Overwrite::Replace, Overwrite::Skip]);
    let hooks = on_first_bytes(hooks, {
        let at = target.join("a");
        move || fs::rename(&other, &at).unwrap()
    });

    let outcome = run(&client, &["/s/a"], &target, &hooks).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert_eq!(hooks.questions().len(), 2);
    assert_eq!(tree(&target), expected(&[("a", Some(b"other"))]));
}

#[tokio::test]
async fn folders_merge_and_wrong_kinds_fail_the_item() {
    let fake = Fake::new()
        .file("/s/d/new", b"new".to_vec())
        .file("/s/d/sub/c", b"c".to_vec())
        .file("/s/x", b"file".to_vec())
        .file("/s/y/inner", b"inner".to_vec())
        .file("/s/z", b"z".to_vec());
    let (client, _control) = start(fake, short()).await;
    let (_outer, target) = folders();
    fs::create_dir_all(target.join("d/sub")).unwrap();
    fs::write(target.join("d/keep"), b"keep").unwrap();
    fs::create_dir(target.join("x")).unwrap();
    fs::write(target.join("y"), b"mine").unwrap();
    let hooks = Hooks::new();

    let sources = ["/s/d", "/s/x", "/s/y", "/s/z"];
    let outcome = run(&client, &sources, &target, &hooks).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert_eq!(hooks.questions(), []);
    assert_eq!(
        tree(&target),
        expected(&[
            ("d", None),
            ("d/keep", Some(b"keep")),
            ("d/new", Some(b"new")),
            ("d/sub", None),
            ("d/sub/c", Some(b"c")),
            ("x", None),
            ("y", Some(b"mine")),
            ("z", Some(b"z")),
        ])
    );
    assert_lines(
        &outcome,
        &[
            ("/s/x", "a folder is in the way"),
            ("/s/y", "a file is in the way"),
        ],
    );
}

#[tokio::test]
async fn a_job_never_replaces_its_own_file() {
    let fake = Fake::new()
        .file("/one/a", b"first".to_vec())
        .file("/two/a", b"second".to_vec())
        .file("/twice/a", b"listed twice".to_vec())
        .behaviour(Behaviour::Entries(vec![
            (b"a".to_vec(), 0o100644),
            (b"a".to_vec(), 0o100644),
        ]));
    let (client, _control) = start(fake, short()).await;

    let (_outer, target) = folders();
    let hooks = Hooks::new().answers([Overwrite::ReplaceAll]);
    let outcome = run(&client, &["/one/a", "/two/a"], &target, &hooks).await;

    assert_eq!(
        tree(&target),
        expected(&[("a", Some(b"first")), ("a (2)", Some(b"second"))])
    );
    assert_eq!(hooks.questions(), []);
    assert_lines(&outcome, &[("/two/a", "saved as \"a (2)\"")]);

    let (_outer, target) = folders();
    let outcome = run(&client, &["/twice"], &target, &hooks).await;

    assert_eq!(
        tree(&target),
        expected(&[
            ("twice", None),
            ("twice/a", Some(b"listed twice")),
            ("twice/a (2)", Some(b"listed twice")),
        ])
    );
    assert_lines(&outcome, &[("/twice/a", "saved as \"a (2)\"")]);
}

/// The second of two colliding server names gets a number the server never sent: whatever the
/// user has under it is not asked about, replaced or merged into.
#[tokio::test]
async fn a_numbered_name_only_takes_a_free_one() {
    let fake = Fake::new()
        .file("/one/x", b"first".to_vec())
        .file("/two/x", b"second".to_vec())
        .file("/one/d/a", b"first".to_vec())
        .file("/two/d/b", b"second".to_vec());
    let (client, _control) = start(fake, short()).await;
    let (_outer, target) = folders();
    fs::write(target.join("x"), b"old").unwrap();
    fs::write(target.join("x (2)"), b"mine").unwrap();
    fs::create_dir(target.join("d (2)")).unwrap();
    fs::write(target.join("d (2)/keep"), b"keep").unwrap();
    let hooks = Hooks::new().answers([Overwrite::ReplaceAll]);

    let sources = ["/one/x", "/two/x", "/one/d", "/two/d"];
    let outcome = run(&client, &sources, &target, &hooks).await;

    assert_eq!(outcome.ending, Ending::Done);
    // the one question is about the name the server did send
    assert_eq!(hooks.questions(), [("x".to_owned(), false)]);
    assert_eq!(
        tree(&target),
        expected(&[
            ("d", None),
            ("d/a", Some(b"first")),
            ("d (2)", None),
            ("d (2)/keep", Some(b"keep")),
            ("d (3)", None),
            ("d (3)/b", Some(b"second")),
            ("x", Some(b"first")),
            ("x (2)", Some(b"mine")),
            ("x (3)", Some(b"second")),
        ])
    );
    assert_lines(
        &outcome,
        &[
            ("/two/x", "saved as \"x (3)\", because another item"),
            ("/two/d", "saved as \"d (3)\", because another item"),
        ],
    );
}

/// Also when it appears under the numbered name while the file is on its way, and also when it is
/// neither a file nor a folder of the kind that goes there.
#[tokio::test]
async fn a_numbered_name_taken_during_a_transfer_or_by_another_kind_is_passed_over() {
    let fake = Fake::new()
        .file("/one/x", b"first".to_vec())
        .generated("/two/x", MIB)
        .file("/one/y", b"first".to_vec())
        .file("/two/y", b"second".to_vec());
    let (client, _control) = start(fake, short()).await;
    let (_outer, target) = folders();
    fs::create_dir(target.join("y (2)")).unwrap();
    let at = target.join("x (2)");
    // more than the two small files: the large one is under way
    let acted = std::sync::atomic::AtomicBool::new(false);
    let hooks = Hooks::new().on_progress(move |progress| {
        if progress.files_done == 1
            && progress.bytes_done > 5
            && !acted.swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            fs::write(&at, b"appeared").unwrap();
        }
    });

    let sources = ["/one/x", "/two/x", "/one/y", "/two/y"];
    let outcome = run(&client, &sources, &target, &hooks).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert_eq!(hooks.questions(), []);
    assert_eq!(fs::read(target.join("x (2)")).unwrap(), b"appeared");
    assert!(fs::read(target.join("x (3)")).unwrap() == generated(MIB));
    assert!(target.join("y (2)").is_dir());
    assert_eq!(fs::read(target.join("y (3)")).unwrap(), b"second");
    assert!(!has_part(&target));
    assert_lines(
        &outcome,
        &[
            ("/two/x", "saved as \"x (3)\""),
            ("/two/y", "saved as \"y (3)\""),
        ],
    );
}

/// Two names that the file system, but not the names, show to be one file. A hard link made
/// during the job stands in for that.
#[cfg(unix)]
#[tokio::test]
async fn a_name_that_is_one_of_the_jobs_files_gets_a_number() {
    let fake = Fake::new()
        .file("/s/a", b"first".to_vec())
        .file("/s/b", b"second".to_vec());
    let (client, _control) = start(fake, short()).await;
    let (_outer, target) = folders();
    // `b (2)` is the user's, so the next free number is 3.
    fs::write(target.join("b (2)"), b"mine").unwrap();
    let (a, b) = (target.join("a"), target.join("b"));
    let hooks = Hooks::new()
        .answers([Overwrite::ReplaceAll])
        .on_progress(move |progress| {
            if progress.files_done == 1 && !b.exists() {
                fs::hard_link(&a, &b).unwrap();
            }
        });

    let outcome = run(&client, &["/s/a", "/s/b"], &target, &hooks).await;

    assert_eq!(
        tree(&target),
        expected(&[
            ("a", Some(b"first")),
            ("b", Some(b"first")),
            ("b (2)", Some(b"mine")),
            ("b (3)", Some(b"second")),
        ])
    );
    assert_eq!(hooks.questions(), []);
    assert_lines(&outcome, &[("/s/b", "this job already wrote")]);
}

#[tokio::test]
async fn bad_data_fails_the_file_and_leaves_nothing() {
    let early = "the file changed or the server stopped early";
    let far_more = "far more than";
    let a = || b"/s/a".to_vec();
    let cases = [
        (
            Fake::new()
                .file("/s/a", b"abc".to_vec())
                .behaviour(Behaviour::TooMuchData),
            "more data than was asked for",
        ),
        (
            Fake::new()
                .file("/s/a", b"abc".to_vec())
                .behaviour(Behaviour::EmptyData),
            "empty reply",
        ),
        (
            Fake::new()
                .file("/s/a", b"abc".to_vec())
                .behaviour(Behaviour::AnnounceSize(a(), 100)),
            early,
        ),
        (
            Fake::new()
                .generated("/s/a", 100_000)
                .behaviour(Behaviour::AnnounceSize(a(), u64::MAX)),
            early,
        ),
        (
            Fake::new()
                .generated("/s/a", 65 * MIB)
                .behaviour(Behaviour::AnnounceSize(a(), 0)),
            far_more,
        ),
        (
            Fake::new()
                .generated("/s/a", 64 * MIB + 1)
                .behaviour(Behaviour::NoSize(a())),
            far_more,
        ),
    ];
    for (fake, sentence) in cases {
        let (client, control) = start(fake, short()).await;
        let (_outer, target) = folders();
        fs::write(target.join("a"), b"old").unwrap();
        let hooks = Hooks::new().answers([Overwrite::Replace]);

        let outcome = run(&client, &["/s/a"], &target, &hooks).await;

        assert_eq!(outcome.ending, Ending::Done, "{sentence}");
        assert_lines(&outcome, &[("/s/a", sentence)]);
        assert_eq!(
            tree(&target),
            expected(&[("a", Some(b"old"))]),
            "{sentence}"
        );
        handles_closed(&control).await;
    }
}

#[tokio::test]
async fn a_server_that_announces_no_size_is_believed() {
    let fake = Fake::new()
        .generated("/s/a", 100_000)
        .behaviour(Behaviour::NoSize(b"/s/a".to_vec()));
    let (client, _control) = start(fake, short()).await;
    let (_outer, target) = folders();

    done_without_report(&run(&client, &["/s/a"], &target, &Hooks::new()).await);

    assert!(fs::read(target.join("a")).unwrap() == generated(100_000));
}

/// A file may grow while it is read.
#[tokio::test]
async fn a_file_that_is_longer_than_announced_is_taken_whole() {
    let fake = Fake::new()
        .generated("/s/a", MIB)
        .behaviour(Behaviour::AnnounceSize(b"/s/a".to_vec(), 10));
    let (client, _control) = start(fake, short()).await;
    let (_outer, target) = folders();
    let hooks = Hooks::new();

    done_without_report(&run(&client, &["/s/a"], &target, &hooks).await);

    assert!(fs::read(target.join("a")).unwrap() == generated(MIB));
    let last = hooks.progressed().pop().unwrap();
    assert_eq!((last.bytes_done, last.bytes_total), (MIB, MIB));
}

/// 8 MiB, of which the server sends the first and then falls silent.
fn stalling() -> Fake {
    Fake::new()
        .generated("/s/a", 8 * MIB)
        .behaviour(Behaviour::StallReadAt(MIB))
}

#[tokio::test]
async fn cancel_and_a_cut_leave_no_temporary_file() {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum End {
        Cancel,
        Cut,
        Silence,
    }
    for end in [End::Cancel, End::Cut, End::Silence] {
        let options = SftpOptions {
            request_timeout: Duration::from_secs(if end == End::Silence { 1 } else { 60 }),
            ..SftpOptions::default()
        };
        let (client, control) = start(stalling(), options).await;
        let control = Arc::new(control);
        let (_outer, target) = folders();
        fs::write(target.join("a"), b"old").unwrap();
        let hooks = Hooks::new().answers([Overwrite::Replace]);
        let cancel = hooks.cancel().clone();
        let seen = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let hooks = hooks.on_progress({
            let (control, target, seen) = (control.clone(), target.clone(), seen.clone());
            move |progress| {
                if progress.bytes_done == MIB && end != End::Silence {
                    seen.store(has_part(&target), std::sync::atomic::Ordering::SeqCst);
                    match end {
                        End::Cancel => cancel.cancel(),
                        _ => control.cut(),
                    }
                }
            }
        });

        let outcome = run(&client, &["/s/a"], &target, &hooks).await;

        match end {
            End::Cancel => {
                assert_eq!(outcome.ending, Ending::Cancelled);
                assert!(!client.is_lost());
            }
            End::Cut => {
                let Ending::Failed(error) = outcome.ending else {
                    panic!("{:?}", outcome.ending);
                };
                assert!(error.is_lost(), "{error:?}");
            }
            End::Silence => assert_eq!(outcome.ending, Ending::Failed(SftpError::TimedOut)),
        }
        if end != End::Silence {
            assert!(
                seen.load(std::sync::atomic::Ordering::SeqCst),
                "the temporary file was there: {end:?}"
            );
        }
        assert_eq!(tree(&target), expected(&[("a", Some(b"old"))]), "{end:?}");
    }
}

#[tokio::test]
async fn cancel_ends_a_job_that_waits_for_the_server() {
    for stalled in [Op::Lstat, Op::Opendir, Op::Open, Op::Read] {
        let fake = Fake::new()
            .file("/s/d/a", b"1".to_vec())
            .behaviour(Behaviour::Stall(stalled));
        // The default request timeout is far above the test's patience.
        let (client, _control) = start(fake, SftpOptions::default()).await;
        let (_outer, target) = folders();
        let hooks = Hooks::new();
        let cancel = hooks.cancel().clone();
        let canceller = tokio::spawn(async move {
            sleep(Duration::from_millis(200)).await;
            cancel.cancel();
        });

        let outcome = run(&client, &["/s/d"], &target, &hooks).await;

        assert_eq!(outcome.ending, Ending::Cancelled, "{stalled:?}");
        assert!(!has_part(&target), "{stalled:?}");
        canceller.await.unwrap();
    }
}

#[tokio::test]
async fn a_job_cancelled_before_it_starts_writes_nothing() {
    let (client, control) = start(two_files(), short()).await;
    let (_outer, target) = folders();
    let hooks = Hooks::new();
    hooks.cancel().cancel();

    let outcome = run(&client, &["/s"], &target, &hooks).await;

    assert_eq!(outcome.ending, Ending::Cancelled);
    assert_eq!(tree(&target), expected(&[]));
    assert_eq!(control.opened(), 0);
}

#[tokio::test]
async fn a_dropped_job_leaves_no_temporary_file() {
    let (client, control) = start(stalling(), SftpOptions::default()).await;
    let (_outer, target) = folders();
    let hooks = Arc::new(Hooks::new());
    let job = tokio::spawn({
        let (client, hooks, target) = (client.clone(), hooks.clone(), target.clone());
        async move { download(&client, &[path("/s/a")], &target, &*hooks).await }
    });
    eventually("the first MiB", || {
        hooks.progressed().iter().any(|p| p.bytes_done == MIB)
    })
    .await;
    assert!(has_part(&target));

    job.abort();

    eventually("the temporary file gone", || tree(&target).is_empty()).await;
    drop(control);
}

/// Drops the job, or cancels it, after more and more steps: at no point may a temporary file stay
/// or a file be incomplete under its name.
#[tokio::test]
async fn a_job_ended_at_any_point_leaves_only_whole_files() {
    let fake = (0..4).fold(Fake::new(), |fake, n| {
        fake.generated(format!("/s/d/sub{n}/f"), 100_000)
    });
    let (client, control) = start(fake, short()).await;
    let whole = generated(100_000);
    let check = |target: &Path| {
        tree(target).iter().all(|(name, bytes)| {
            !name.contains(".fernjo-part") && bytes.as_ref().is_none_or(|b| *b == whole)
        })
    };
    for round in 0..150_u64 {
        let (_outer, target) = folders();
        let hooks = Arc::new(Hooks::new());
        let job = tokio::spawn({
            let (client, hooks, target) = (client.clone(), hooks.clone(), target.clone());
            async move { download(&client, &[path("/s/d")], &target, &*hooks).await }
        });
        sleep(Duration::from_micros(round * 150)).await;
        if round % 2 == 0 {
            job.abort();
        } else {
            hooks.cancel().cancel();
        }
        let _ = timeout(WAIT, job).await.expect("the job ends");

        eventually(&format!("only whole files, round {round}"), || {
            check(&target)
        })
        .await;
        // A local step that was under way finishes in a task of its own.
        sleep(Duration::from_millis(5)).await;
        assert!(check(&target), "round {round}: {:?}", tree(&target).keys());
    }
    handles_closed(&control).await;
}

#[tokio::test]
async fn an_unwritable_target_fails_each_item() {
    // Permission bits do not stop root, which the test image runs as: the target is a file.
    let fake = two_files().file("/s/d/c", b"c".to_vec());
    let (client, control) = start(fake, short()).await;
    let outer = tempfile::tempdir().unwrap();
    let file = outer.path().join("file");
    fs::write(&file, b"mine").unwrap();
    let missing = outer.path().join("missing");
    for target in [&file, &missing] {
        let sources = ["/s/a", "/s/b", "/s/d"];
        let outcome = run(&client, &sources, target, &Hooks::new()).await;

        assert_eq!(outcome.ending, Ending::Done);
        assert_lines(
            &outcome,
            &[
                ("/s/a", "not a folder"),
                ("/s/b", "not a folder"),
                ("/s/d", "not a folder"),
            ],
        );
        assert_eq!(tree(outer.path()), expected(&[("file", Some(b"mine"))]));
    }
    assert_eq!(control.open_handles(), 0);
}

#[tokio::test]
async fn a_job_above_a_limit_writes_nothing() {
    let options = SftpOptions {
        limits: fernjo_ssh::sftp::JobLimits {
            items: 2,
            ..Default::default()
        },
        ..short()
    };
    let (client, _control) = start(two_files(), options).await;
    let (_outer, target) = folders();

    let outcome = run(&client, &["/s"], &target, &Hooks::new()).await;

    assert_eq!(outcome.ending, Ending::Failed(SftpError::JobTooLarge));
    assert_eq!(tree(&target), expected(&[]));
}

/// Windows resolves the short name `REPORT~1.TXT` to a file the user knows under another name: it
/// is never replaced, and a folder is never merged into.
#[cfg(windows)]
#[tokio::test]
async fn a_short_name_never_replaces_or_merges() {
    let (_outer, target) = folders();
    let file = target.join("report-2025-final.txt");
    let folder = target.join("holiday-pictures");
    fs::write(&file, b"mine").unwrap();
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("keep"), b"keep").unwrap();
    let is_alias_of = |short: &str, long: &Path| {
        fs::canonicalize(target.join(short)).ok() == fs::canonicalize(long).ok()
    };
    if !is_alias_of("REPORT~1.TXT", &file) || !is_alias_of("HOLIDA~1", &folder) {
        eprintln!("skipped: this volume creates no short names");
        return;
    }
    let fake = Fake::new()
        .file("/s/REPORT~1.TXT", b"server".to_vec())
        .file("/s/HOLIDA~1/keep", b"server".to_vec());
    let (client, _control) = start(fake, short()).await;
    let hooks = Hooks::new().answers([Overwrite::ReplaceAll]);

    let sources = ["/s/REPORT~1.TXT", "/s/HOLIDA~1"];
    let outcome = run(&client, &sources, &target, &hooks).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert_eq!(hooks.questions(), []);
    assert_eq!(
        tree(&target),
        expected(&[
            ("HOLIDA~1 (2)", None),
            ("HOLIDA~1 (2)/keep", Some(b"server")),
            ("REPORT~1 (2).TXT", Some(b"server")),
            ("holiday-pictures", None),
            ("holiday-pictures/keep", Some(b"keep")),
            ("report-2025-final.txt", Some(b"mine")),
        ])
    );
    assert_lines(
        &outcome,
        &[
            ("/s/REPORT~1.TXT", "stands for another"),
            ("/s/HOLIDA~1", "stands for another"),
        ],
    );
}

/// A junction at `at` that leads to the folder `to`; unlike a symbolic link it needs no
/// privilege.
#[cfg(windows)]
fn junction(at: &Path, to: &Path) {
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .args([at, to])
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
}

/// A junction in the target folder is a link: nothing is written through it or in its place,
/// whether a folder or a file goes to its name, and also further down.
#[cfg(windows)]
#[tokio::test]
async fn a_junction_in_the_target_is_never_written_through() {
    let (outer, target) = folders();
    let outside = outer.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("keep"), b"keep").unwrap();
    fs::create_dir(target.join("e")).unwrap();
    for at in ["d", "f", "e/sub"] {
        junction(&target.join(at.replace('/', "\\")), &outside);
    }
    let fake = Fake::new()
        .file("/s/d/keep", b"server".to_vec())
        .file("/s/f", b"server".to_vec())
        .file("/s/e/sub/keep", b"server".to_vec());
    let (client, _control) = start(fake, short()).await;
    let hooks = Hooks::new().answers([Overwrite::ReplaceAll]);

    let sources = ["/s/d", "/s/f", "/s/e"];
    let outcome = run(&client, &sources, &target, &hooks).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert_eq!(hooks.questions(), []);
    assert_lines(
        &outcome,
        &[
            ("/s/d", "link is in the way"),
            ("/s/f", "link is in the way"),
            ("/s/e/sub", "link is in the way"),
        ],
    );
    assert_eq!(
        tree(&outside),
        expected(&[("keep", Some(b"keep"))]),
        "something was written through a junction"
    );
    // the junctions are still there, and no temporary file is
    assert_eq!(
        tree(&target),
        expected(&[("d", None), ("e", None), ("e/sub", None), ("f", None)])
    );
}

/// A name that differs only in letter case is the same one on Windows and macOS: it asks.
#[cfg(any(windows, target_os = "macos"))]
#[tokio::test]
async fn a_name_that_differs_in_case_asks() {
    let fake = Fake::new().file("/s/Report.TXT", b"server".to_vec());
    let (client, _control) = start(fake, short()).await;
    let (_outer, target) = folders();
    fs::write(target.join("report.txt"), b"mine").unwrap();
    if !target.join("Report.TXT").exists() {
        eprintln!("skipped: this volume tells letter case apart");
        return;
    }
    let hooks = Hooks::new().answers([Overwrite::Skip]);

    run(&client, &["/s/Report.TXT"], &target, &hooks).await;

    assert_eq!(hooks.questions(), [("Report.TXT".to_owned(), false)]);
    assert_eq!(fs::read(target.join("report.txt")).unwrap(), b"mine");
}
