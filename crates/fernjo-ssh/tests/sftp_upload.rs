//! Upload against the in-process fake server from a temporary folder (runs everywhere, CI
//! included). What is written lands on the user's server: nothing may be replaced without an
//! answer, nothing written through a link, and no partial file may stay under a real name.

mod sftp_support;

use std::fs;
use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use fernjo_ssh::sftp::{
    Cancel, Ending, JobHooks, JobLimits, Outcome, Overwrite, OverwriteQuestion, Progress,
    RemotePath, SftpClient, SftpError, SftpOptions, upload,
};
use sftp_support::{Behaviour, Control, Fake, Hooks, Op, generated_byte, start};
use tempfile::TempDir;
use tokio::time::{sleep, timeout};

const WAIT: Duration = Duration::from_secs(120);
/// More than the requests under way at once carry, so a transfer has several rounds.
const BIG: u64 = 2 * 1024 * 1024;

fn short() -> SftpOptions {
    SftpOptions {
        request_timeout: Duration::from_secs(5),
        ..SftpOptions::default()
    }
}

fn path(bytes: &str) -> RemotePath {
    RemotePath::new(bytes.as_bytes().to_vec()).unwrap()
}

async fn run<H: JobHooks>(client: &SftpClient, sources: &[PathBuf], hooks: &H) -> Outcome {
    timeout(WAIT, upload(client, sources, &path("/up"), hooks))
        .await
        .expect("the job ends")
}

fn generated(len: u64) -> Vec<u8> {
    (0..len).map(generated_byte).collect()
}

/// A local folder with these files; parents are made.
fn local(files: &[(&str, &[u8])]) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (name, bytes) in files {
        let at = dir.path().join(name);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(at, bytes).unwrap();
    }
    dir
}

fn under(dir: &TempDir, names: &[&str]) -> Vec<PathBuf> {
    names.iter().map(|name| dir.path().join(name)).collect()
}

/// The paths of the fake's tree that are below `/up`, relative to it.
fn uploaded(control: &Control) -> Vec<String> {
    control
        .paths()
        .iter()
        .filter_map(|p| p.strip_prefix(b"/up/"))
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .collect()
}

fn parts(control: &Control) -> Vec<String> {
    uploaded(control)
        .into_iter()
        .filter(|p| p.ends_with(".fernjo-part"))
        .collect()
}

fn text(control: &Control, path: &str) -> String {
    let bytes = control.read(path).unwrap_or_else(|| panic!("no {path}"));
    String::from_utf8(bytes).unwrap()
}

fn assert_clean(outcome: &Outcome) {
    assert_eq!(outcome.ending, Ending::Done);
    assert_eq!(outcome.report.lines, Vec::<String>::new());
}

/// Exactly one line, which says all of `words`.
fn assert_line(outcome: &Outcome, words: &[&str]) {
    let lines = &outcome.report.lines;
    assert_eq!(lines.len(), 1, "{lines:?}");
    for word in words {
        assert!(lines[0].contains(word), "no {word:?} in {lines:?}");
    }
}

/// A line that says all of `words`, then one that names `target`, replaced through a link.
fn assert_line_and_replaced(outcome: &Outcome, words: &[&str], target: &str) {
    let lines = &outcome.report.lines;
    assert_eq!(lines.len(), 2, "{lines:?}");
    for word in words {
        assert!(lines[0].contains(word), "no {word:?} in {lines:?}");
    }
    let replaced = format!("\"{target}\", which a link points to, was replaced");
    assert!(lines[1].contains(&replaced), "no {replaced} in {lines:?}");
}

/// Waits for what a task of its own does on the server.
async fn eventually(what: &str, done: impl Fn() -> bool) {
    timeout(Duration::from_secs(20), async {
        while !done() {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what}"));
}

type Seen = Arc<OnceLock<Arc<Control>>>;

/// Runs `act` on the server once, at the first progress report that carries bytes of a file.
fn during_transfer(act: impl Fn(&Control) + Send + Sync + 'static) -> (Hooks, Seen) {
    during(Hooks::new(), act)
}

fn during(hooks: Hooks, act: impl Fn(&Control) + Send + Sync + 'static) -> (Hooks, Seen) {
    let seen = Seen::default();
    let (control, done) = (seen.clone(), AtomicBool::new(false));
    let hooks = hooks.on_progress(move |now| {
        if now.bytes_done > 0 && !done.swap(true, Ordering::SeqCst) {
            act(control.get().expect("set before the job runs"));
        }
    });
    (hooks, seen)
}

/// The fake started, with its control where the hooks find it.
async fn start_seen(fake: Fake, seen: &Seen) -> (SftpClient, Arc<Control>) {
    let (client, control) = start(fake, short()).await;
    let control = Arc::new(control);
    assert!(seen.set(control.clone()).is_ok());
    (client, control)
}

fn server() -> Fake {
    Fake::new().dir("/up")
}

#[tokio::test]
async fn uploads_a_tree_via_temporary_names() {
    let big = generated(BIG);
    let dir = local(&[
        ("tree/big.bin", &big),
        ("tree/empty", b""),
        ("tree/sub/a b é #'.txt", b"inner"),
        ("single", b"one"),
    ]);
    fs::create_dir(dir.path().join("tree/hollow")).unwrap();
    let (client, control) = start(server(), short()).await;
    let hooks = Hooks::new();

    let outcome = run(&client, &under(&dir, &["tree", "single"]), &hooks).await;

    assert_clean(&outcome);
    assert_eq!(
        uploaded(&control),
        [
            "single",
            "tree",
            "tree/big.bin",
            "tree/empty",
            "tree/hollow",
            "tree/sub",
            "tree/sub/a b é #'.txt",
        ]
    );
    assert_eq!(control.read("/up/tree/big.bin"), Some(big));
    assert_eq!(text(&control, "/up/tree/empty"), "");
    assert_eq!(text(&control, "/up/tree/sub/a b é #'.txt"), "inner");
    assert_eq!(text(&control, "/up/single"), "one");
    // Bytes only ever went to temporary names.
    for written in control.written_paths() {
        let written = String::from_utf8(written).unwrap();
        assert!(written.ends_with(".fernjo-part"), "{written}");
    }
    // New files get their names with a plain rename and the server's permissions.
    let changes = control.changes();
    assert!(!changes.iter().any(|c| c.starts_with("fsetstat")));
    assert!(!changes.iter().any(|c| c.starts_with("posix-rename")));
    assert!(!changes.iter().any(|c| c.starts_with("remove")));
    assert_eq!(control.mode("/up/single"), Some(0o644));
    assert_eq!(control.open_handles(), 0);
    assert_eq!(hooks.questions(), []);
    let last = hooks.progressed().pop().unwrap();
    assert_eq!((last.files_done, last.files_total), (4, 4));
    assert_eq!((last.bytes_done, last.bytes_total), (BIG + 8, BIG + 8));
}

#[cfg(unix)]
#[tokio::test]
async fn a_chosen_link_is_followed_and_inner_links_are_skipped() {
    use std::os::unix::fs::symlink;
    let dir = local(&[("real/file", b"data"), ("other/secret", b"secret")]);
    let at = |name: &str| dir.path().join(name);
    symlink(at("real"), at("chosen")).unwrap();
    symlink(at("real/file"), at("chosen-file")).unwrap();
    symlink(at("other"), at("real/folder-link")).unwrap();
    symlink(at("other/secret"), at("real/file-link")).unwrap();
    symlink(at("nowhere"), at("real/dangling")).unwrap();
    let _socket = std::os::unix::net::UnixListener::bind(at("real/socket")).unwrap();
    let (client, control) = start(server(), short()).await;
    let hooks = Hooks::new();

    let sources = under(&dir, &["chosen", "chosen-file"]);
    let outcome = run(&client, &sources, &hooks).await;

    assert_eq!(outcome.ending, Ending::Done);
    // A chosen link keeps its own name.
    assert_eq!(uploaded(&control), ["chosen", "chosen-file", "chosen/file"]);
    assert_eq!(text(&control, "/up/chosen-file"), "data");
    let lines = &outcome.report.lines;
    assert_eq!(lines.len(), 4, "{lines:?}");
    for (name, why) in [
        ("dangling", "links are not followed"),
        ("file-link", "links are not followed"),
        ("folder-link", "links are not followed"),
        ("socket", "not a file or folder"),
    ] {
        assert!(
            lines.iter().any(|l| l.contains(name) && l.contains(why)),
            "{name}: {lines:?}"
        );
    }
}

#[tokio::test]
async fn existing_files_ask_and_keep_their_permissions() {
    let dir = local(&[
        ("d/private", b"new private"),
        ("d/kept", b"new kept"),
        ("d/fresh", b"new fresh"),
    ]);
    let fake = server()
        .file("/up/d/private", "old private")
        .mode("/up/d/private", 0o600)
        .file("/up/d/kept", "old kept")
        .file("/up/d/other", "other");
    let (client, control) = start(fake, short()).await;
    // In the order of the names: "kept", then "private".
    let hooks = Hooks::new().answers([Overwrite::Skip, Overwrite::Replace]);

    let outcome = run(&client, &under(&dir, &["d"]), &hooks).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert_line(&outcome, &["kept", "Skipped"]);
    // The folder was merged without a question.
    assert_eq!(
        hooks.questions(),
        [("kept".to_owned(), false), ("private".to_owned(), false)]
    );
    assert_eq!(text(&control, "/up/d/private"), "new private");
    assert_eq!(control.mode("/up/d/private"), Some(0o600));
    assert_eq!(text(&control, "/up/d/kept"), "old kept");
    assert_eq!(text(&control, "/up/d/other"), "other");
    assert_eq!(text(&control, "/up/d/fresh"), "new fresh");
    let changes = control.changes();
    assert!(
        changes.iter().any(|c| c.starts_with("posix-rename")),
        "{changes:?}"
    );
    assert!(!changes.iter().any(|c| c.starts_with("remove")));
    assert!(parts(&control).is_empty());
}

#[tokio::test]
async fn the_permission_bits_of_the_old_file_are_set_exactly() {
    let dir = local(&[("tool", b"new")]);
    let fake = server().file("/up/tool", "old").mode("/up/tool", 0o751);
    let (client, control) = start(fake, short()).await;
    let hooks = Hooks::new().answers([Overwrite::Replace]);

    let outcome = run(&client, &under(&dir, &["tool"]), &hooks).await;

    assert_clean(&outcome);
    assert_eq!(control.mode("/up/tool"), Some(0o751));
    assert!(control.changes().iter().any(|c| c.starts_with("fsetstat")));
}

/// The new file belongs to whoever uploads it: setuid or setgid taken from the old one would let
/// whoever made that one run the new content with the uploader's rights.
#[tokio::test]
async fn setuid_setgid_and_sticky_are_not_carried_to_the_new_file() {
    for old in [0o4755, 0o2775, 0o1777, 0o6751] {
        let dir = local(&[("tool", b"new")]);
        let fake = server().file("/up/tool", "old").mode("/up/tool", old);
        let (client, control) = start(fake, short()).await;
        let hooks = Hooks::new().answers([Overwrite::Replace]);

        let outcome = run(&client, &under(&dir, &["tool"]), &hooks).await;

        assert_eq!(outcome.ending, Ending::Done);
        assert_eq!(control.mode("/up/tool"), Some(old & 0o777), "{old:o}");
        assert_line(&outcome, &["tool", "setuid, setgid", "were not set"]);
    }
}

/// One line says it for all of them: a report keeps only its first 100 lines, and a line per file
/// would push out what failed.
#[tokio::test]
async fn dropped_bits_crowd_out_no_failure() {
    let names: Vec<String> = (0..105).map(|at| format!("shared/{at:03}")).collect();
    let mut files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"new"[..])).collect();
    // walked last: a folder is in the way of this file
    files.push(("zz", b"new"));
    let dir = local(&files);
    let mut fake = server().dir("/up/zz");
    for name in &names {
        fake = fake
            .file(format!("/up/{name}"), "old")
            .mode(format!("/up/{name}"), 0o2664);
    }
    let (client, _control) = start(fake, short()).await;
    let hooks = Hooks::new().answers([Overwrite::ReplaceAll]);

    let outcome = run(&client, &under(&dir, &["shared", "zz"]), &hooks).await;

    assert_eq!(outcome.ending, Ending::Done);
    let lines = &outcome.report.lines;
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(lines[0].contains("zz"), "{lines:?}");
    assert!(lines[1].contains("105 files"), "{lines:?}");
    assert!(lines[1].contains("000"), "{lines:?}");
    assert!(lines[1].contains("were not set"), "{lines:?}");
}

#[tokio::test]
async fn a_replacement_is_private_while_it_is_written() {
    let big = generated(BIG);
    for old in [0o6751, 0o1777, 0o644, 0o444, 0o070] {
        let dir = local(&[("tool", &big)]);
        let during: Arc<OnceLock<u32>> = Arc::default();
        let noted = during.clone();
        let (hooks, seen) = during_transfer(move |control| {
            let part = format!("/up/{}", parts(control)[0]);
            noted.set(control.mode(part).unwrap()).unwrap();
        });
        let fake = server().file("/up/tool", "old").mode("/up/tool", old);
        let (client, control) = start_seen(fake, &seen).await;
        let hooks = hooks.answers([Overwrite::Replace]);

        let outcome = run(&client, &under(&dir, &["tool"]), &hooks).await;

        assert_eq!(outcome.ending, Ending::Done);
        assert_eq!(control.asked_modes(), [Some(old & 0o700)], "{old:o}");
        assert_eq!(during.get(), Some(&(old & 0o700)), "{old:o}");
        assert_eq!(control.mode("/up/tool"), Some(old & 0o777), "{old:o}");
    }
    // A new file is left to the server.
    let dir = local(&[("new", b"new")]);
    let (client, control) = start(server(), short()).await;
    assert_clean(&run(&client, &under(&dir, &["new"]), &Hooks::new()).await);
    assert_eq!(control.asked_modes(), [None]);
}

#[tokio::test]
async fn answers_for_all_ask_once() {
    for (answer, expected) in [(Overwrite::ReplaceAll, "new"), (Overwrite::SkipAll, "old")] {
        let dir = local(&[("a", b"new"), ("b", b"new")]);
        let fake = server().file("/up/a", "old").file("/up/b", "old");
        let (client, control) = start(fake, short()).await;
        let hooks = Hooks::new().answers([answer]);

        let outcome = run(&client, &under(&dir, &["a", "b"]), &hooks).await;

        assert_eq!(outcome.ending, Ending::Done);
        assert_eq!(hooks.questions().len(), 1);
        assert_eq!(text(&control, "/up/a"), expected);
        assert_eq!(text(&control, "/up/b"), expected);
    }
}

#[tokio::test]
async fn replace_all_given_for_a_file_does_not_cover_the_file_behind_a_link() {
    let files: [(&str, &[u8]); 4] = [("a", b"a"), ("b", b"b"), ("c", b"c"), ("d", b"d")];
    let fake = || {
        server()
            .file("/up/a", "old")
            .file("/data/b", "old")
            .link("/up/b", "/data/b")
            .file("/data/c", "old")
            .link("/up/c", "/data/c")
            .file("/up/d", "old")
    };
    // Replace all for "a"; "b" is a link, so it is asked about all the same.
    for (second, b, c, asked) in [
        (Overwrite::ReplaceAll, "b", "c", 2),
        (Overwrite::Skip, "old", "old", 3),
        (Overwrite::SkipAll, "old", "old", 2),
    ] {
        let dir = local(&files);
        let (client, control) = start(fake(), short()).await;
        let answers = [Overwrite::ReplaceAll, second, Overwrite::Skip];
        let hooks = Hooks::new().answers(answers);

        let outcome = run(&client, &under(&dir, &["a", "b", "c", "d"]), &hooks).await;

        assert_eq!(outcome.ending, Ending::Done, "{second:?}");
        assert_eq!(hooks.questions().len(), asked, "{second:?}");
        assert_eq!(hooks.questions()[1], ("b".to_owned(), true));
        assert_eq!(text(&control, "/up/a"), "a");
        assert_eq!(text(&control, "/data/b"), b, "{second:?}");
        assert_eq!(text(&control, "/data/c"), c, "{second:?}");
        // "Skip all" later holds for plain files too.
        let d = if second == Overwrite::SkipAll {
            "old"
        } else {
            "d"
        };
        assert_eq!(text(&control, "/up/d"), d, "{second:?}");
    }
}

#[tokio::test]
async fn a_link_to_a_file_replaces_its_target() {
    let dir = local(&[("name", b"new")]);
    let fake = server()
        .file("/data/target", "old")
        .mode("/data/target", 0o640)
        .link("/up/name", "/data/target");
    let (client, control) = start(fake, short()).await;
    let hooks = Hooks::new().answers([Overwrite::Replace]);

    let outcome = run(&client, &under(&dir, &["name"]), &hooks).await;

    assert_eq!(outcome.ending, Ending::Done);
    // The report names the file that was replaced: the question named only the link.
    assert_line(
        &outcome,
        &["name: ", "\"/data/target\"", "a link", "was replaced"],
    );
    assert_eq!(hooks.questions(), [("name".to_owned(), true)]);
    assert_eq!(text(&control, "/data/target"), "new");
    assert_eq!(control.mode("/data/target"), Some(0o640));
    // The link is still a link.
    assert_eq!(control.mode("/up/name"), Some(0o777));
    assert_eq!(text(&control, "/up/name"), "new");
    assert_eq!(uploaded(&control), ["name"]);
    // The temporary file was next to the target.
    let written = control.written_paths();
    assert!(
        written.iter().all(|p| p.starts_with(b"/data/target.")),
        "{written:?}"
    );

    // Skip keeps both.
    let fake = server()
        .file("/data/target", "old")
        .link("/up/name", "/data/target");
    let (client, control) = start(fake, short()).await;
    let hooks = Hooks::new().answers([Overwrite::Skip]);
    let outcome = run(&client, &under(&dir, &["name"]), &hooks).await;
    assert_line(&outcome, &["Skipped"]);
    assert_eq!(text(&control, "/data/target"), "old");
    assert!(control.changes().is_empty());
}

#[tokio::test]
async fn replacements_through_links_are_all_named_and_crowd_out_no_failure() {
    let names: Vec<String> = (0..101).map(|at| format!("shared/{at:03}")).collect();
    let mut files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"new"[..])).collect();
    // walked last: a folder is in the way of this file
    files.push(("zz", b"new"));
    let dir = local(&files);
    let mut fake = server().dir("/up/zz");
    for name in &names {
        fake = fake
            .file(format!("/data/{name}"), "old")
            .link(format!("/up/{name}"), format!("/data/{name}"));
    }
    let (client, _control) = start(fake, short()).await;
    let hooks = Hooks::new().answers([Overwrite::ReplaceAll]);

    let outcome = run(&client, &under(&dir, &["shared", "zz"]), &hooks).await;

    assert_eq!(outcome.ending, Ending::Done);
    let lines = &outcome.report.lines;
    assert_eq!(lines.len(), 100, "{lines:?}");
    assert!(lines[0].contains("a folder is in the way"), "{lines:?}");
    for (at, line) in lines.iter().enumerate().skip(1) {
        let target = format!("\"/data/shared/{:03}\"", at - 1);
        assert!(line.contains(&target), "no {target} in {line}");
    }
    assert_eq!(outcome.report.more, 2);
}

#[tokio::test]
async fn a_realpath_that_keeps_links_fails_the_item() {
    let dir = local(&[("name", b"new")]);
    let fake = server()
        .file("/data/target", "old")
        .link("/up/name", "/data/target")
        .behaviour(Behaviour::RealpathKeepsLinks);
    let (client, control) = start(fake, short()).await;
    let hooks = Hooks::new().answers([Overwrite::Replace]);

    let outcome = run(&client, &under(&dir, &["name"]), &hooks).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert_line(&outcome, &["name", "which file the link points to"]);
    assert_eq!(hooks.questions(), []);
    assert!(control.changes().is_empty(), "{:?}", control.changes());
    assert_eq!(text(&control, "/data/target"), "old");
}

#[tokio::test]
async fn a_realpath_that_names_another_file_fails_the_item() {
    let dir = local(&[("name", b"new")]);
    let fake = server()
        .file("/data/target", "old")
        .file("/data/unrelated", "not the link's file")
        .link("/up/name", "/data/target")
        .behaviour(Behaviour::Realpath(b"/data/unrelated".to_vec()));
    let (client, control) = start(fake, short()).await;
    let hooks = Hooks::new().answers([Overwrite::Replace]);

    let outcome = run(&client, &under(&dir, &["name"]), &hooks).await;

    assert_line(&outcome, &["which file the link points to"]);
    assert!(control.changes().is_empty(), "{:?}", control.changes());
}

#[tokio::test]
async fn links_and_wrong_kinds_in_the_way_fail_the_item() {
    let dir = local(&[
        ("linked-folder/inner", b"1"),
        ("to-folder", b"2"),
        ("dangling", b"3"),
        ("file-here/inner", b"4"),
        ("folder-here", b"5"),
        ("socket-here", b"6"),
        ("fine", b"7"),
        ("dangling-folder/inner", b"8"),
    ]);
    let fake = server()
        .dir("/data/dir")
        .link("/up/linked-folder", "/data/dir")
        .link("/up/to-folder", "/data/dir")
        .link("/up/dangling", "/data/nothing")
        .link("/up/dangling-folder", "/data/nothing")
        .file("/up/file-here", "a file")
        .dir("/up/folder-here")
        .special("/up/socket-here");
    let (client, control) = start(fake, short()).await;
    let before = control.paths();
    let hooks = Hooks::new().answers([Overwrite::ReplaceAll]);
    let sources = under(
        &dir,
        &[
            "linked-folder",
            "to-folder",
            "dangling",
            "file-here",
            "folder-here",
            "socket-here",
            "fine",
            "dangling-folder",
        ],
    );

    let outcome = run(&client, &sources, &hooks).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert_eq!(hooks.questions(), []);
    let lines = &outcome.report.lines;
    assert_eq!(lines.len(), 7, "{lines:?}");
    for (index, words) in [
        ["linked-folder", "never uploaded through a link"],
        ["to-folder", "link to a folder"],
        ["dangling", "points nowhere"],
        ["file-here", "a file is in the way"],
        ["folder-here", "a folder is in the way"],
        ["socket-here", "not a file or folder is in the way"],
        ["dangling-folder", "never uploaded through a link"],
    ]
    .iter()
    .enumerate()
    {
        for word in words {
            assert!(lines[index].contains(word), "{word}: {lines:?}");
        }
    }
    // Only the one file that had a free name arrived.
    let mut expected = before;
    expected.push(b"/up/fine".to_vec());
    expected.sort();
    assert_eq!(control.paths(), expected);
    assert_eq!(text(&control, "/up/file-here"), "a file");
}

#[tokio::test]
async fn something_of_an_unknown_kind_is_left_alone() {
    // The server sends no permissions: nothing says what is there.
    let dir = local(&[("what", b"new"), ("folder/x", b"x")]);
    let fake = server()
        .file("/up/what", "old")
        .dir("/up/folder")
        .behaviour(Behaviour::NoType(b"/up/what".to_vec()))
        .behaviour(Behaviour::NoType(b"/up/folder".to_vec()));
    let (client, control) = start(fake, short()).await;
    let hooks = Hooks::new().answers([Overwrite::ReplaceAll]);

    let outcome = run(&client, &under(&dir, &["what", "folder"]), &hooks).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert_eq!(hooks.questions(), []);
    assert_eq!(outcome.report.lines.len(), 2, "{:?}", outcome.report.lines);
    assert!(control.changes().is_empty(), "{:?}", control.changes());
}

#[tokio::test]
async fn a_target_that_cannot_be_checked_is_left_alone() {
    // The folder cannot be listed, so nothing says under which name the file is there.
    let dir = local(&[("file", b"new"), ("other", b"other")]);
    let fake = server().file("/up/file", "old").mode("/up", 0o300);
    let (client, control) = start(fake, short()).await;
    let hooks = Hooks::new().answers([Overwrite::ReplaceAll]);

    let outcome = run(&client, &under(&dir, &["file", "other"]), &hooks).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert_eq!(hooks.questions(), []);
    assert_line(&outcome, &["file", "could not be checked"]);
    assert_eq!(text(&control, "/up/file"), "old");
    assert_eq!(text(&control, "/up/other"), "other");
}

#[tokio::test]
async fn another_name_for_a_folder_is_never_merged_into() {
    let dir = local(&[("docs/x", b"x")]);
    let fake = server()
        .file("/up/Docs/kept", "kept")
        .behaviour(Behaviour::Alias(b"/up/docs".to_vec(), b"/up/Docs".to_vec()));
    let (client, control) = start(fake, short()).await;

    let outcome = run(&client, &under(&dir, &["docs"]), &Hooks::new()).await;

    assert_line(&outcome, &["docs (2)", "stands for another"]);
    assert_eq!(
        uploaded(&control),
        ["Docs", "Docs/kept", "docs (2)", "docs (2)/x"]
    );
}

#[tokio::test]
async fn a_folder_that_refuses_new_files_leaves_the_original() {
    let dir = local(&[("locked/file", b"new"), ("locked/sub/x", b"x")]);
    let fake = server()
        .file("/up/locked/file", "old")
        .behaviour(Behaviour::DenyCreate(b"/up/locked".to_vec()));
    let (client, control) = start(fake, short()).await;
    let hooks = Hooks::new().answers([Overwrite::Replace]);

    let outcome = run(&client, &under(&dir, &["locked"]), &hooks).await;

    assert_eq!(outcome.ending, Ending::Done);
    let lines = &outcome.report.lines;
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(lines[0].contains("file"), "{lines:?}");
    assert!(lines[0].contains("temporary file"), "{lines:?}");
    assert!(lines[0].contains("does not allow this"), "{lines:?}");
    assert!(lines[1].contains("folder could not be made"), "{lines:?}");
    assert_eq!(text(&control, "/up/locked/file"), "old");
    assert!(control.changes().is_empty(), "{:?}", control.changes());
}

#[tokio::test]
async fn a_refused_step_keeps_the_original() {
    for (behaviour, why) in [
        (Behaviour::RefuseFsetstat, "permissions"),
        (Behaviour::FailWrite, "refused"),
        (Behaviour::FailClose, "refused"),
        (Behaviour::FailRename, "refused"),
    ] {
        let dir = local(&[("file", b"new")]);
        let fake = server()
            .file("/up/file", "old")
            .mode("/up/file", 0o4600)
            .behaviour(behaviour.clone());
        let (client, control) = start(fake, short()).await;
        let hooks = Hooks::new().answers([Overwrite::Replace]);

        let outcome = run(&client, &under(&dir, &["file"]), &hooks).await;

        assert_eq!(outcome.ending, Ending::Done, "{behaviour:?}");
        assert_line(&outcome, &["file", why]);
        assert_eq!(uploaded(&control), ["file"], "{behaviour:?}");
        assert_eq!(text(&control, "/up/file"), "old", "{behaviour:?}");
        assert_eq!(control.mode("/up/file"), Some(0o4600));
        assert_eq!(control.open_handles(), 0, "{behaviour:?}");
    }
}

#[tokio::test]
async fn without_posix_rename_remove_then_rename() {
    let dir = local(&[("file", b"new")]);
    let fake = server()
        .file("/up/file", "old")
        .mode("/up/file", 0o600)
        .behaviour(Behaviour::NoPosixRename);
    let (client, control) = start(fake, short()).await;
    let hooks = Hooks::new().answers([Overwrite::Replace]);

    let outcome = run(&client, &under(&dir, &["file"]), &hooks).await;

    assert_clean(&outcome);
    assert_eq!(text(&control, "/up/file"), "new");
    assert_eq!(control.mode("/up/file"), Some(0o600));
    assert_eq!(uploaded(&control), ["file"]);
    let changes = control.changes();
    let at = |start: &str| changes.iter().position(|c| c.starts_with(start));
    assert!(
        at("remove /up/file") < at("rename /up/file."),
        "{changes:?}"
    );
    assert!(at("remove /up/file").is_some(), "{changes:?}");
}

#[tokio::test]
async fn without_posix_rename_a_failed_rename_keeps_the_temporary_file() {
    let dir = local(&[("file", b"new"), ("next", b"next")]);
    let fake = server()
        .file("/up/file", "old")
        .behaviour(Behaviour::NoPosixRename)
        .behaviour(Behaviour::FailRename);
    let (client, control) = start(fake, short()).await;
    let hooks = Hooks::new().answers([Overwrite::Replace]);

    let outcome = run(&client, &under(&dir, &["file"]), &hooks).await;

    assert_eq!(outcome.ending, Ending::Done);
    let left = parts(&control);
    assert_eq!(left.len(), 1, "{left:?}");
    assert_line(&outcome, &["file", "kept as", &left[0]]);
    assert_eq!(text(&control, &format!("/up/{}", left[0])), "new");
    assert_eq!(control.open_handles(), 0);
}

#[tokio::test]
async fn without_posix_rename_a_refused_removal_leaves_the_original() {
    let dir = local(&[("file", b"new")]);
    let fake = server()
        .file("/up/file", "old")
        .behaviour(Behaviour::NoPosixRename)
        .behaviour(Behaviour::Refuse(b"/up/file".to_vec()));
    let (client, control) = start(fake, short()).await;
    let hooks = Hooks::new().answers([Overwrite::Replace]);

    let outcome = run(&client, &under(&dir, &["file"]), &hooks).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert_line(&outcome, &["file", "could not be removed"]);
    assert_eq!(text(&control, "/up/file"), "old");
    assert_eq!(uploaded(&control), ["file"]);
}

#[tokio::test]
async fn sources_with_the_same_name_are_numbered_and_never_replaced() {
    let dir = local(&[
        ("1/x.txt", b"first"),
        ("2/x.txt", b"second"),
        ("3/x.txt", b"third"),
        ("1/d/f", b"d first"),
        ("2/d/f", b"d second"),
    ]);
    let fake = server()
        .file("/up/x.txt", "old")
        .file("/up/x (2).txt", "someone else's")
        .file("/up/d/f", "old f");
    let (client, control) = start(fake, short()).await;
    let hooks = Hooks::new().answers([Overwrite::ReplaceAll]);
    let sources = under(&dir, &["1/x.txt", "2/x.txt", "3/x.txt", "1/d", "2/d"]);

    let outcome = run(&client, &sources, &hooks).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert_eq!(text(&control, "/up/x.txt"), "first");
    // A numbered name is only ever a free one.
    assert_eq!(text(&control, "/up/x (2).txt"), "someone else's");
    assert_eq!(text(&control, "/up/x (3).txt"), "second");
    assert_eq!(text(&control, "/up/x (4).txt"), "third");
    assert_eq!(text(&control, "/up/d/f"), "d first");
    assert_eq!(text(&control, "/up/d (2)/f"), "d second");
    let lines = &outcome.report.lines;
    assert_eq!(lines.len(), 3, "{lines:?}");
    for (line, name) in lines.iter().zip(["x (3).txt", "x (4).txt", "d (2)"]) {
        assert!(
            line.contains("uploaded as") && line.contains(name),
            "{line}"
        );
    }
}

#[tokio::test]
async fn another_name_for_a_file_is_never_replaced() {
    // The server finds "Report" under "report" too, as a folding file system does.
    let dir = local(&[("report", b"new")]);
    let fake = server()
        .file("/up/Report", "old")
        .behaviour(Behaviour::Alias(
            b"/up/report".to_vec(),
            b"/up/Report".to_vec(),
        ));
    let (client, control) = start(fake, short()).await;
    let hooks = Hooks::new().answers([Overwrite::ReplaceAll]);

    let outcome = run(&client, &under(&dir, &["report"]), &hooks).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert_eq!(hooks.questions(), []);
    assert_eq!(text(&control, "/up/Report"), "old");
    assert_eq!(text(&control, "/up/report (2)"), "new");
    assert_line(
        &outcome,
        &["uploaded as \"report (2)\"", "stands for another"],
    );
}

#[tokio::test]
async fn a_job_recognises_its_own_file_under_another_name() {
    // "A" and "a" are one file on the server, two files here.
    let dir = local(&[("1/A", b"upper"), ("2/a", b"lower")]);
    let fake = server().behaviour(Behaviour::Alias(b"/up/a".to_vec(), b"/up/A".to_vec()));
    let (client, control) = start(fake, short()).await;
    let hooks = Hooks::new().answers([Overwrite::ReplaceAll]);

    let outcome = run(&client, &under(&dir, &["1/A", "2/a"]), &hooks).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert_eq!(hooks.questions(), []);
    assert_eq!(text(&control, "/up/A"), "upper");
    assert_eq!(text(&control, "/up/a (2)"), "lower");
    assert_line(&outcome, &["a (2)"]);
}

#[tokio::test]
async fn a_link_never_leads_to_a_file_the_job_uploaded() {
    let dir = local(&[("1/one", b"one"), ("1/two", b"two"), ("2/file", b"file")]);
    // Both links lead to the same file; a third one to the file the job makes first.
    let fake = server()
        .file("/data/shared", "old")
        .link("/up/one", "/data/shared")
        .link("/up/two", "/data/shared");
    let (client, control) = start(fake, short()).await;
    let hooks = Hooks::new().answers([Overwrite::ReplaceAll]);

    let outcome = run(&client, &under(&dir, &["1/one", "1/two"]), &hooks).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert_eq!(text(&control, "/data/shared"), "one");
    assert_eq!(text(&control, "/up/two (2)"), "two");
    assert_line_and_replaced(
        &outcome,
        &["two (2)", "this job already wrote"],
        "/data/shared",
    );

    // The same through a target folder that is reached by a link: "/up" is "/real".
    let fake = Fake::new()
        .dir("/real")
        .link("/up", "/real")
        .link("/real/two", "/real/file");
    let (client, control) = start(fake, short()).await;
    let hooks = Hooks::new().answers([Overwrite::ReplaceAll]);

    let outcome = run(&client, &under(&dir, &["2/file", "1/two"]), &hooks).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert_eq!(hooks.questions(), []);
    assert_eq!(text(&control, "/real/file"), "file");
    assert_eq!(text(&control, "/real/two (2)"), "two");
}

#[tokio::test]
async fn a_file_replaced_through_a_link_is_not_replaced_again_under_its_own_name() {
    // "/up/a" leads to "/up/z", also when the target folder is reached through a link.
    for linked_target in [false, true] {
        let dir = local(&[("a", b"through the link"), ("z", b"by name")]);
        let folder = if linked_target { "/real" } else { "/up" };
        let mut fake = Fake::new()
            .file(format!("{folder}/z"), "old")
            .link(format!("{folder}/a"), format!("{folder}/z"));
        if linked_target {
            fake = fake.link("/up", "/real");
        }
        let (client, control) = start(fake, short()).await;
        let hooks = Hooks::new().answers([Overwrite::ReplaceAll]);

        let outcome = run(&client, &under(&dir, &["a", "z"]), &hooks).await;

        let target = format!("{folder}/z");
        assert_line_and_replaced(&outcome, &["z (2)", "this job already wrote"], &target);
        assert_eq!(text(&control, &format!("{folder}/z")), "through the link");
        assert_eq!(text(&control, &format!("{folder}/z (2)")), "by name");
        assert_eq!(hooks.questions(), [("a".to_owned(), true)]);
    }
}

#[tokio::test]
async fn two_links_to_names_that_differ_in_case_are_taken_for_one_file() {
    // The server may fold the case of a name: the second one is not risked.
    let dir = local(&[("one", b"one"), ("two", b"two")]);
    let fake = server()
        .file("/data/File", "upper")
        .file("/data/file", "lower")
        .link("/up/one", "/data/File")
        .link("/up/two", "/data/file");
    let (client, control) = start(fake, short()).await;
    let hooks = Hooks::new().answers([Overwrite::ReplaceAll]);

    let outcome = run(&client, &under(&dir, &["one", "two"]), &hooks).await;

    assert_line_and_replaced(
        &outcome,
        &["two (2)", "this job already wrote"],
        "/data/File",
    );
    assert_eq!(text(&control, "/data/File"), "one");
    assert_eq!(text(&control, "/data/file"), "lower");
    assert_eq!(text(&control, "/up/two (2)"), "two");
}

#[tokio::test]
async fn a_server_that_does_not_say_what_is_there_gets_nothing_there() {
    let dir = local(&[("file", b"new"), ("other", b"other")]);
    let fake = server()
        .file("/up/file", "old")
        .behaviour(Behaviour::RefuseStat(b"/up/file".to_vec()));
    let (client, control) = start(fake, short()).await;
    let hooks = Hooks::new().answers([Overwrite::ReplaceAll]);

    let outcome = run(&client, &under(&dir, &["file", "other"]), &hooks).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert_eq!(hooks.questions(), []);
    assert_line(&outcome, &["file", "does not allow this"]);
    assert_eq!(control.read("/up/file"), Some(b"old".to_vec()));
    assert_eq!(text(&control, "/up/other"), "other");
}

#[tokio::test]
async fn a_local_file_that_keeps_growing_ends() {
    let big = generated(BIG);
    let dir = local(&[("file", &big)]);
    let file = dir.path().join("file");
    let hooks = Hooks::new().on_progress(move |now| {
        if now.bytes_done > 0 {
            let handle = fs::OpenOptions::new().write(true).open(&file).unwrap();
            let longer = BIG + 65 * 1024 * 1024;
            if handle.metadata().unwrap().len() < longer {
                handle.set_len(longer).unwrap();
            }
        }
    });
    let fake = server().behaviour(Behaviour::CountWrites);
    let (client, control) = start(fake, short()).await;

    let outcome = run(&client, &under(&dir, &["file"]), &hooks).await;

    assert_line(&outcome, &["kept growing"]);
    assert!(uploaded(&control).is_empty());
}

#[tokio::test]
async fn something_that_appears_during_the_upload_is_asked_about() {
    let big = generated(BIG);
    for (answer, expected) in [
        (Overwrite::Replace, None),
        (Overwrite::Skip, Some("theirs")),
    ] {
        let dir = local(&[("file", &big)]);
        let (hooks, seen) = during(Hooks::new().answers([answer]), |control| {
            control.put_file("/up/file", b"theirs");
        });
        let (client, control) = start_seen(server(), &seen).await;

        let outcome = run(&client, &under(&dir, &["file"]), &hooks).await;

        assert_eq!(outcome.ending, Ending::Done);
        assert_eq!(hooks.questions(), [("file".to_owned(), false)]);
        match expected {
            Some(theirs) => assert_eq!(text(&control, "/up/file"), theirs),
            None => assert_eq!(control.read("/up/file"), Some(big.clone())),
        }
        assert!(parts(&control).is_empty());
        eventually("a handle stays open", || control.open_handles() == 0).await;
    }
}

#[tokio::test]
async fn a_file_that_changes_during_the_upload_is_asked_about_again() {
    let big = generated(BIG);
    let dir = local(&[("file", &big)]);
    let (hooks, seen) = during(
        Hooks::new().answers([Overwrite::Replace, Overwrite::Skip]),
        |control| control.put_file("/up/file", b"changed meanwhile"),
    );
    let fake = server().file("/up/file", "old").mode("/up/file", 0o4755);
    let (client, control) = start_seen(fake, &seen).await;

    let outcome = run(&client, &under(&dir, &["file"]), &hooks).await;

    assert_eq!(hooks.questions().len(), 2);
    assert_line(&outcome, &["Skipped"]);
    assert_eq!(text(&control, "/up/file"), "changed meanwhile");
    assert!(parts(&control).is_empty());
}

#[tokio::test]
async fn a_link_that_appears_during_the_upload_is_not_written_through() {
    let big = generated(BIG);
    let dir = local(&[("file", &big)]);
    let (hooks, seen) = during_transfer(|control| control.put_link("/up/file", "/data/nothing"));
    let (client, control) = start_seen(server(), &seen).await;

    let outcome = run(&client, &under(&dir, &["file"]), &hooks).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert_line(&outcome, &["points nowhere"]);
    assert_eq!(uploaded(&control), ["file"]);
    assert_eq!(control.mode("/up/file"), Some(0o777));
}

/// Makes the folder "/up/d" a link to "/data" while a question is open.
struct Swapping {
    hooks: Hooks,
    control: Seen,
}

impl Swapping {
    fn answering(answer: Overwrite) -> Self {
        Self {
            hooks: Hooks::new().answers([answer]),
            control: Seen::default(),
        }
    }
}

impl JobHooks for Swapping {
    fn progress(&self, now: &Progress) {
        self.hooks.progress(now);
    }
    fn ask_overwrite(&self, question: OverwriteQuestion) -> impl Future<Output = Overwrite> + Send {
        let control = self.control.get().expect("set before the job runs");
        control.put_link("/up/d", "/data");
        control.put_file("/data/file", b"elsewhere");
        self.hooks.ask_overwrite(question)
    }
    fn cancel(&self) -> &Cancel {
        self.hooks.cancel()
    }
}

#[tokio::test]
async fn a_folder_swapped_during_a_question_gets_nothing_later_either() {
    for answer in [Overwrite::Replace, Overwrite::Skip] {
        // In the order of the names: "a" asks, then come "b", "sub", "y" and "z". Where the
        // link leads, there is a folder "sub" and a file "z", and no "y".
        let dir = local(&[
            ("d/a", b"a"),
            ("d/b", b"b"),
            ("d/sub/c", b"c"),
            ("d/y/c", b"c"),
            ("d/z", b"z"),
        ]);
        let hooks = Swapping::answering(answer);
        let fake = server()
            .file("/up/d/a", "old")
            .dir("/data/sub")
            .file("/data/z", "elsewhere");
        let (client, control) = start_seen(fake, &hooks.control).await;

        let outcome = run(&client, &under(&dir, &["d"]), &hooks).await;

        assert_eq!(outcome.ending, Ending::Done);
        assert!(control.changes().is_empty(), "{:?}", control.changes());
        let lines = &outcome.report.lines;
        // Nothing found through the link is asked about.
        assert_eq!(hooks.hooks.questions().len(), 1, "{answer:?}");
        assert_eq!(lines.len(), 5, "{answer:?}: {lines:?}");
        for (line, name) in lines.iter().zip(["d/a", "d/b", "d/sub", "d/y", "d/z"]) {
            // A line names the local path, which Windows writes with backslashes.
            let line = line.replace(std::path::MAIN_SEPARATOR, "/");
            assert!(line.contains(name), "{lines:?}");
        }
        for line in &lines[1..] {
            assert!(line.contains("took the place of its folder"), "{line}");
        }
    }
}

#[tokio::test]
async fn a_question_deeper_down_has_the_folders_above_checked_again() {
    let dir = local(&[("d/sub/c", b"c"), ("d/z", b"z")]);
    let hooks = Swapping::answering(Overwrite::Skip);
    let fake = server().file("/up/d/sub/c", "old").dir("/data");
    let (client, control) = start_seen(fake, &hooks.control).await;

    let outcome = run(&client, &under(&dir, &["d"]), &hooks).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert!(control.changes().is_empty(), "{:?}", control.changes());
    let lines = &outcome.report.lines;
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(
        lines[1].contains("took the place of its folder"),
        "{lines:?}"
    );
}

#[tokio::test]
async fn a_folder_swapped_for_a_link_during_a_question_gets_nothing() {
    let dir = local(&[("d/file", b"new")]);
    let hooks = Swapping::answering(Overwrite::Replace);
    let fake = server().file("/up/d/file", "old").dir("/data");
    let (client, control) = start_seen(fake, &hooks.control).await;

    let outcome = run(&client, &under(&dir, &["d"]), &hooks).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert_line(&outcome, &["file", "link"]);
    assert_eq!(text(&control, "/data/file"), "elsewhere");
    assert!(control.changes().is_empty(), "{:?}", control.changes());
}

#[tokio::test]
async fn cancel_removes_the_temporary_file() {
    // As the answer to a question.
    let dir = local(&[("file", b"new")]);
    let (client, control) = start(server().file("/up/file", "old"), short()).await;
    let outcome = run(&client, &under(&dir, &["file"]), &Hooks::new()).await;
    assert_eq!(outcome.ending, Ending::Cancelled);
    assert!(control.changes().is_empty());

    // During the transfer.
    let big = generated(BIG);
    let dir = local(&[("file", &big), ("later", b"later")]);
    let cancel: Arc<OnceLock<Cancel>> = Arc::default();
    let at = cancel.clone();
    let hooks = Hooks::new().on_progress(move |now| {
        if now.bytes_done > 0 {
            at.get().expect("set before the job runs").cancel();
        }
    });
    assert!(cancel.set(hooks.cancel().clone()).is_ok());
    let (client, control) = start(server(), short()).await;

    let outcome = run(&client, &under(&dir, &["file", "later"]), &hooks).await;

    assert_eq!(outcome.ending, Ending::Cancelled);
    assert_eq!(outcome.report.lines, Vec::<String>::new());
    assert!(uploaded(&control).is_empty(), "{:?}", uploaded(&control));
    assert_eq!(control.open_handles(), 0);
    assert!(!client.is_lost());
}

#[tokio::test]
async fn cancel_while_a_request_stalls_ends_the_job() {
    for behaviour in [
        Behaviour::Stall(Op::Lstat),
        Behaviour::Stall(Op::Open),
        Behaviour::Stall(Op::Write),
        Behaviour::Stall(Op::Fsetstat),
    ] {
        let dir = local(&[("file", b"new")]);
        let fake = server()
            .file("/up/file", "old")
            .behaviour(behaviour.clone());
        let options = SftpOptions {
            request_timeout: Duration::from_secs(1),
            ..SftpOptions::default()
        };
        let (client, control) = start(fake, options).await;
        let hooks = Hooks::new().answers([Overwrite::Replace]);
        let cancel = hooks.cancel().clone();
        let canceller = tokio::spawn(async move {
            sleep(Duration::from_millis(200)).await;
            cancel.cancel();
        });

        let outcome = run(&client, &under(&dir, &["file"]), &hooks).await;

        canceller.await.unwrap();
        assert_eq!(outcome.ending, Ending::Cancelled, "{behaviour:?}");
        assert_eq!(text(&control, "/up/file"), "old", "{behaviour:?}");
        // A temporary file that was made cannot be removed past the stalled request.
        let left = parts(&control);
        if left.is_empty() {
            assert!(outcome.report.lines.is_empty(), "{behaviour:?}");
        } else {
            assert_line(&outcome, &["may be left", &left[0]]);
        }
    }
}

#[tokio::test]
async fn a_silent_server_ends_the_job_as_lost() {
    let dir = local(&[("file", b"new")]);
    let fake = server().behaviour(Behaviour::StallWriteAt(0));
    let options = SftpOptions {
        request_timeout: Duration::from_secs(1),
        ..SftpOptions::default()
    };
    let (client, control) = start(fake, options).await;

    let outcome = run(&client, &under(&dir, &["file"]), &Hooks::new()).await;

    assert_eq!(outcome.ending, Ending::Failed(SftpError::TimedOut));
    let left = parts(&control);
    assert_eq!(left.len(), 1);
    assert_line(&outcome, &["may be left", &left[0]]);
    assert!(client.is_lost());
}

#[tokio::test]
async fn a_replacement_in_two_steps_that_is_cut_off_keeps_the_new_file() {
    for stalled in [Op::Remove, Op::Rename] {
        let dir = local(&[("file", b"new")]);
        let fake = server()
            .file("/up/file", "old")
            .behaviour(Behaviour::NoPosixRename)
            .behaviour(Behaviour::Stall(stalled));
        let options = SftpOptions {
            request_timeout: Duration::from_secs(1),
            ..SftpOptions::default()
        };
        let (client, control) = start(fake, options).await;
        let hooks = Hooks::new().answers([Overwrite::Replace]);

        let outcome = run(&client, &under(&dir, &["file"]), &hooks).await;

        assert_eq!(outcome.ending, Ending::Failed(SftpError::TimedOut));
        let left = parts(&control);
        assert_eq!(left.len(), 1, "{stalled:?}");
        assert_eq!(text(&control, &format!("/up/{}", left[0])), "new");
        let word = match stalled {
            Op::Remove => "may be gone",
            _ => "the old file was removed",
        };
        assert_line(&outcome, &["file", word, "may be left", &left[0]]);
        // The server may have carried out the request that was not answered.
        let line = &outcome.report.lines[0];
        assert!(!line.contains("could not take its name"), "{line}");
    }
}

/// Runs a replacement in two steps and drops the job once the removal has reached the server,
/// before its answer is there.
async fn drop_after_the_removal(fake: Fake) -> (TempDir, SftpClient, Control) {
    let dir = local(&[("file", b"new")]);
    let fake = fake
        .file("/up/file", "old")
        .behaviour(Behaviour::NoPosixRename)
        .behaviour(Behaviour::SlowRemove(Duration::from_millis(500)));
    let (client, control) = start(fake, short()).await;
    let hooks = Hooks::new().answers([Overwrite::Replace]);
    let sources = under(&dir, &["file"]);
    let target = path("/up");
    tokio::select! {
        biased;
        () = eventually("no removal arrived", || control.removes() > 0) => {}
        outcome = upload(&client, &sources, &target, &hooks) => {
            panic!("the job ended before it was dropped: {outcome:?}")
        }
    }
    (dir, client, control)
}

#[tokio::test]
async fn a_job_dropped_between_the_two_steps_still_gives_the_new_file_its_name() {
    let (_dir, _client, control) = drop_after_the_removal(server()).await;
    // The old file is gone at this moment.
    assert!(!control.exists("/up/file"));

    eventually("the new file did not get its name", || {
        control.exists("/up/file") && parts(&control).is_empty()
    })
    .await;

    assert_eq!(text(&control, "/up/file"), "new");
}

#[tokio::test]
async fn a_rename_refused_after_the_job_was_dropped_keeps_the_new_file() {
    let fake = server().behaviour(Behaviour::FailRename);
    let (_dir, _client, control) = drop_after_the_removal(fake).await;

    eventually("no rename arrived", || control.renames() > 0).await;
    // Time for anything that would still remove it.
    sleep(Duration::from_millis(200)).await;

    let left = parts(&control);
    assert_eq!(left.len(), 1, "{left:?}");
    assert_eq!(text(&control, &format!("/up/{}", left[0])), "new");
}

#[tokio::test]
async fn a_removal_refused_after_the_job_was_dropped_leaves_only_the_old_file() {
    let fake = server().behaviour(Behaviour::Refuse(b"/up/file".to_vec()));
    let (_dir, _client, control) = drop_after_the_removal(fake).await;

    eventually("the temporary file stays", || parts(&control).is_empty()).await;

    assert_eq!(text(&control, "/up/file"), "old");
    assert_eq!(control.renames(), 0);
}

#[tokio::test]
async fn an_unanswered_replacement_names_the_temporary_file() {
    let dir = local(&[("file", b"new")]);
    let fake = server()
        .file("/up/file", "old")
        .behaviour(Behaviour::Stall(Op::Rename));
    let options = SftpOptions {
        request_timeout: Duration::from_secs(1),
        ..SftpOptions::default()
    };
    let (client, control) = start(fake, options).await;
    let hooks = Hooks::new().answers([Overwrite::Replace]);

    let outcome = run(&client, &under(&dir, &["file"]), &hooks).await;

    assert_eq!(outcome.ending, Ending::Failed(SftpError::TimedOut));
    let left = parts(&control);
    assert_line(&outcome, &["may be left", &left[0]]);
    assert_eq!(text(&control, "/up/file"), "old");
}

#[tokio::test]
async fn a_dropped_job_removes_its_temporary_file() {
    let big = generated(BIG);
    for stall in [BIG / 2, 1] {
        let dir = local(&[("file", &big)]);
        let (client, control) = start(server(), short()).await;
        let control = Arc::new(control);
        let (started, mut running) = tokio::sync::mpsc::unbounded_channel();
        let hooks = Hooks::new().on_progress(move |now| {
            if now.bytes_done >= stall {
                let _ = started.send(());
            }
        });
        let sources = under(&dir, &["file"]);
        let target = path("/up");
        {
            let job = upload(&client, &sources, &target, &hooks);
            tokio::select! {
                biased;
                Some(()) = running.recv() => {}
                _ = job => panic!("the job ended before it was dropped"),
            }
        }
        eventually("the temporary file stays", || {
            uploaded(&control).is_empty() && control.open_handles() == 0
        })
        .await;
    }
}

#[tokio::test]
async fn a_job_dropped_at_any_moment_leaves_no_partial_file() {
    let data = generated(300 * 1024);
    let dir = local(&[("file", &data)]);
    for round in 0..300_u64 {
        let two_steps = round % 2 == 1;
        let mut fake = server().file("/up/file", "old");
        if two_steps {
            fake = fake.behaviour(Behaviour::NoPosixRename);
        }
        let (client, control) = start(fake, short()).await;
        let hooks = Hooks::new().answers([Overwrite::Replace]);
        let sources = under(&dir, &["file"]);
        let target = path("/up");
        let job = upload(&client, &sources, &target, &hooks);
        let _ = timeout(Duration::from_micros(round / 2 * 150), job).await;

        eventually(
            "the file is missing, or a temporary file or handle stays",
            || {
                control.exists("/up/file")
                    && parts(&control).is_empty()
                    && control.open_handles() == 0
            },
        )
        .await;
        let there = control.read("/up/file").unwrap();
        assert!(there == b"old" || there == data, "round {round}");
    }
}

#[tokio::test]
async fn a_cut_connection_names_the_file_left_behind() {
    let big = generated(BIG);
    let dir = local(&[("file", &big), ("later", b"later")]);
    let (hooks, seen) = during_transfer(Control::cut);
    let (client, control) = start_seen(server().file("/up/file", "old"), &seen).await;
    let hooks = hooks.answers([Overwrite::Replace]);

    let outcome = run(&client, &under(&dir, &["file", "later"]), &hooks).await;

    assert_eq!(outcome.ending, Ending::Failed(SftpError::Lost));
    let left = parts(&control);
    assert_eq!(left.len(), 1, "{left:?}");
    assert_line(&outcome, &["file", "may be left", &left[0]]);
    assert_eq!(text(&control, "/up/file"), "old");
}

#[tokio::test]
async fn a_long_name_uploads_through_a_shortened_temporary_name() {
    // 255 bytes in characters of two bytes, which Windows counts as 128 units.
    let name = format!("{}a", "é".repeat(127));
    assert_eq!(name.len(), 255);
    let dir = local(&[(&name, b"long")]);
    let (client, control) = start(server(), short()).await;

    let outcome = run(&client, &under(&dir, &[&name]), &Hooks::new()).await;

    assert_clean(&outcome);
    assert_eq!(uploaded(&control), std::slice::from_ref(&name));
    let written = control.written_paths();
    assert_eq!(written.len(), 1);
    assert!(written[0].len() <= "/up/".len() + 255);
    assert!(written[0].ends_with(b".fernjo-part"));
}

#[tokio::test]
async fn a_vanished_source_fails_only_that_item() {
    let dir = local(&[("a", b"a"), ("c", b"c"), ("d/z", b"z")]);
    let (client, control) = start(server(), short()).await;
    let sources = under(&dir, &["a", "missing", "c", "d"]);

    let outcome = run(&client, &sources, &Hooks::new()).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert_line(&outcome, &["missing", "could not be read"]);
    assert_eq!(uploaded(&control), ["a", "c", "d", "d/z"]);
}

#[tokio::test]
async fn a_source_that_vanishes_after_the_walk_gives_one_line() {
    let dir = local(&[("a", b"a"), ("b", b"b"), ("c", b"c")]);
    let gone = dir.path().join("b");
    let hooks = Hooks::new().on_progress(move |now| {
        if now.files_total > 0 {
            let _ = fs::remove_file(&gone);
        }
    });
    let (client, control) = start(server(), short()).await;

    let outcome = run(&client, &under(&dir, &["a", "b", "c"]), &hooks).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert_line(&outcome, &["b", "could not be read"]);
    assert_eq!(uploaded(&control), ["a", "c"]);
}

#[cfg(unix)]
#[tokio::test]
async fn a_local_folder_swapped_for_a_link_is_not_read_through() {
    let dir = local(&[("d/sub/file", b"chosen"), ("other/file", b"not chosen")]);
    let (sub, other) = (dir.path().join("d/sub"), dir.path().join("other"));
    let swapped = AtomicBool::new(false);
    // After the walk, which reports without totals, and before the file is opened.
    let hooks = Hooks::new().on_progress(move |now| {
        if now.files_total > 0 && !swapped.swap(true, Ordering::SeqCst) {
            fs::remove_dir_all(&sub).unwrap();
            std::os::unix::fs::symlink(&other, &sub).unwrap();
        }
    });
    let (client, control) = start(server(), short()).await;

    let outcome = run(&client, &under(&dir, &["d"]), &hooks).await;

    assert_line(&outcome, &["file", "a link took the place of its folder"]);
    assert_eq!(uploaded(&control), ["d", "d/sub"]);
}

#[cfg(unix)]
#[tokio::test]
async fn a_local_folder_that_cannot_be_read_is_left_out() {
    use std::os::unix::fs::PermissionsExt;
    let dir = local(&[("d/locked/file", b"locked"), ("d/open", b"open")]);
    let locked = dir.path().join("d/locked");
    let mode = |bits| fs::set_permissions(&locked, fs::Permissions::from_mode(bits)).unwrap();
    mode(0);
    // Permissions do not hold back the superuser.
    if fs::read_dir(&locked).is_ok() {
        mode(0o700);
        return;
    }
    let (client, control) = start(server(), short()).await;

    let outcome = run(&client, &under(&dir, &["d"]), &Hooks::new()).await;

    mode(0o700);
    assert_line(&outcome, &["locked", "could not be read"]);
    assert_eq!(uploaded(&control), ["d", "d/open"]);
}

#[cfg(unix)]
#[tokio::test]
async fn an_entry_that_cannot_be_asked_about_does_not_fail_its_folder() {
    use std::os::unix::fs::PermissionsExt;
    let dir = local(&[("d/names-only/file", b"hidden"), ("d/open", b"open")]);
    let folder = dir.path().join("d/names-only");
    let mode = |bits| fs::set_permissions(&folder, fs::Permissions::from_mode(bits)).unwrap();
    // Its names can be read, nothing about them.
    mode(0o400);
    // Permissions do not hold back the superuser.
    if fs::metadata(folder.join("file")).is_ok() {
        mode(0o700);
        return;
    }
    let (client, control) = start(server(), short()).await;

    let outcome = run(&client, &under(&dir, &["d"]), &Hooks::new()).await;

    mode(0o700);
    assert_line(&outcome, &["names-only", "\"file\"", "could not be read"]);
    assert_eq!(uploaded(&control), ["d", "d/names-only", "d/open"]);
}

#[tokio::test]
async fn a_local_file_that_shrinks_fails() {
    let big = generated(BIG);
    let dir = local(&[("file", &big)]);
    let file = dir.path().join("file");
    let hooks = Hooks::new().on_progress(move |now| {
        if now.bytes_done > 0 {
            let handle = fs::OpenOptions::new().write(true).open(&file).unwrap();
            handle.set_len(1).unwrap();
        }
    });
    let (client, control) = start(server().file("/up/file", "old"), short()).await;
    let hooks = hooks.answers([Overwrite::Replace]);

    let outcome = run(&client, &under(&dir, &["file"]), &hooks).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert_line(&outcome, &["file changed"]);
    assert_eq!(text(&control, "/up/file"), "old");
    assert_eq!(uploaded(&control), ["file"]);
}

#[tokio::test]
async fn a_job_above_a_limit_uploads_nothing() {
    let dir = local(&[("d/a", b"a"), ("d/b", b"b"), ("d/e/deep", b"deep")]);
    let limits = JobLimits::default();
    for limits in [
        JobLimits { items: 3, ..limits },
        JobLimits { depth: 2, ..limits },
        JobLimits {
            name_bytes: 5,
            ..limits
        },
    ] {
        let options = SftpOptions { limits, ..short() };
        let (client, control) = start(server(), options).await;

        let outcome = run(&client, &under(&dir, &["d"]), &Hooks::new()).await;

        assert_eq!(
            outcome.ending,
            Ending::Failed(SftpError::JobTooLarge),
            "{limits:?}"
        );
        assert!(uploaded(&control).is_empty(), "{limits:?}");
    }
    // Exactly at the limits is fine.
    let limits = JobLimits {
        items: 5,
        depth: 3,
        name_bytes: 8,
    };
    let (client, _control) = start(server(), SftpOptions { limits, ..short() }).await;
    assert_clean(&run(&client, &under(&dir, &["d"]), &Hooks::new()).await);
}

#[cfg(all(unix, not(target_os = "macos")))]
#[tokio::test]
async fn a_name_that_is_not_utf8_uploads_with_its_bytes() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let dir = local(&[]);
    let at = dir.path().join(OsStr::from_bytes(b"a\xff"));
    fs::write(&at, b"bytes").unwrap();
    let (client, control) = start(server(), short()).await;

    let outcome = run(&client, &[at], &Hooks::new()).await;

    assert_clean(&outcome);
    assert_eq!(
        control.read(b"/up/a\xff".as_slice()),
        Some(b"bytes".to_vec())
    );
}

#[cfg(windows)]
#[tokio::test]
async fn a_name_with_an_unpaired_surrogate_is_reported() {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    let dir = local(&[("d/fine", b"fine")]);
    let odd = OsString::from_wide(&[u16::from(b'a'), 0xd800]);
    fs::write(dir.path().join("d").join(odd), b"odd").unwrap();
    let (client, control) = start(server(), short()).await;

    let outcome = run(&client, &under(&dir, &["d"]), &Hooks::new()).await;

    assert_line(&outcome, &["name cannot be used"]);
    assert_eq!(uploaded(&control), ["d", "d/fine"]);
}

#[tokio::test]
async fn a_target_that_is_not_there_gets_nothing() {
    let dir = local(&[("file", b"file")]);
    let (client, control) = start(Fake::new(), short()).await;

    let outcome = run(&client, &under(&dir, &["file"]), &Hooks::new()).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert_line(&outcome, &["file", "not there"]);
    assert!(control.changes().is_empty());
}
