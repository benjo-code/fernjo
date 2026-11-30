//! Tests of the file panel commands against the in-process fake SFTP server of `fernjo-ssh`: no
//! SSH connection, a client attached to a restored session.

use std::future::Future;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tauri::ipc::{Channel, InvokeResponseBody};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::{Instant, sleep, timeout, timeout_at};

use super::*;
use crate::connect_plan::Target;

#[path = "../../../crates/fernjo-ssh/tests/sftp_support/mod.rs"]
mod sftp_support;

use fernjo_ssh::sftp::SftpOptions;
use sftp_support::{Behaviour, Control, Fake, HOME, MTIME, Op};

const WAIT: Duration = Duration::from_secs(10);

fn tree() -> Fake {
    Fake::new()
        .dir("/home/user/docs")
        .file("/home/user/docs/a.txt", "abc")
        .file("/home/user/notes.txt", "hello")
        .link("/home/user/to_docs", "/home/user/docs")
        .link("/home/user/to_file", "/home/user/notes.txt")
        .link("/home/user/to_nothing", "/home/user/gone")
}

/// A session that exists but never connected: what a restored tab is.
fn restored(st: &AppState) -> String {
    restored_on(st, Channel::new(|_: InvokeResponseBody| Ok(())))
}

fn restored_on(st: &AppState, channel: Channel<InvokeResponseBody>) -> String {
    let target = Target::Quick(fernjo_core::parse_quick("u@127.0.0.1:1").unwrap());
    st.sessions.restore(st, target, channel, 80, 24).unwrap()
}

/// Gives the session a shell whose SFTP client talks to the fake.
async fn attach(st: &AppState, id: &str, fake: Fake) -> Control {
    let (client, control) = sftp_support::start(fake, SftpOptions::default()).await;
    st.sessions.files_of(id).attach_client(client);
    control
}

/// For the no-secret guard: a session with a file panel.
pub(crate) fn guard_session(st: &AppState) -> String {
    let id = restored(st);
    tauri::async_runtime::block_on(attach(st, &id, tree()));
    id
}

/// For the no-secret guard: a session whose job events are collected.
pub(crate) fn guard_session_with_events(st: &AppState) -> (String, Arc<Mutex<Vec<String>>>) {
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&events);
    let channel = Channel::new(move |body: InvokeResponseBody| {
        if let InvokeResponseBody::Json(text) = body {
            sink.lock().unwrap().push(text);
        }
        Ok(())
    });
    let id = restored_on(st, channel);
    tauri::async_runtime::block_on(attach(st, &id, tree()));
    (id, events)
}

/// For the no-secret guard: waits until job `job` of the session is finished and returns every
/// event, with the finished one last or near it.
pub(crate) fn guard_events(st: &AppState, id: &str, events: &Mutex<Vec<String>>) -> String {
    let files = st.sessions.files_of(id);
    let deadline = std::time::Instant::now() + WAIT;
    while files.has_unfinished() {
        assert!(std::time::Instant::now() < deadline, "the job never ended");
        std::thread::sleep(Duration::from_millis(5));
    }
    // the event of the last change may still be on its way
    loop {
        let all = events.lock().unwrap().join("|");
        if all.contains("\"state\":\"done\"") {
            return all;
        }
        assert!(std::time::Instant::now() < deadline, "no end: {all}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

struct Rig {
    dir: tempfile::TempDir,
    st: AppState,
    id: String,
    control: Control,
    events: Events,
}

async fn rig(fake: Fake) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let st = AppState::open(Some(dir.path().to_path_buf()));
    let (channel, events) = recorder();
    let id = restored_on(&st, channel);
    let control = attach(&st, &id, fake).await;
    Rig {
        dir,
        st,
        id,
        control,
        events,
    }
}

/// The job events of one session, in the order they arrived.
struct Events {
    rx: UnboundedReceiver<Value>,
    /// Every job received so far.
    seen: Vec<Value>,
}

fn recorder() -> (Channel<InvokeResponseBody>, Events) {
    let (tx, rx) = unbounded_channel();
    let channel = Channel::new(move |body: InvokeResponseBody| {
        if let InvokeResponseBody::Json(text) = body {
            let mut event: Value = serde_json::from_str(&text).unwrap();
            if event["kind"] == "job" {
                let _ = tx.send(event["job"].take());
            }
        }
        Ok(())
    });
    (
        channel,
        Events {
            rx,
            seen: Vec::new(),
        },
    )
}

impl Events {
    /// Reads events until one satisfies `wanted`.
    async fn wait(&mut self, wanted: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + WAIT;
        loop {
            let job = timeout_at(deadline, self.rx.recv())
                .await
                .ok()
                .flatten()
                .unwrap_or_else(|| panic!("no such job event; seen {:?}", self.seen));
            self.seen.push(job.clone());
            if wanted(&job) {
                return job;
            }
        }
    }

    /// The next event that shows job `id` in `state`.
    async fn job(&mut self, id: u64, state: &str) -> Value {
        self.wait(|job| job["id"] == id && job["state"] == state)
            .await
    }

    /// The next event with a question of job `id`.
    async fn question(&mut self, id: u64) -> Value {
        self.wait(|job| job["id"] == id && !job["question"].is_null())
            .await
    }

    /// The states job `id` was seen in, in order.
    fn states(&self, id: u64) -> Vec<&str> {
        self.seen
            .iter()
            .filter(|job| job["id"] == id)
            .map(|job| job["state"].as_str().unwrap())
            .collect()
    }
}

impl Rig {
    async fn open(&self) -> ListingView {
        sftp_open(&self.st, &self.id).await.unwrap()
    }

    async fn go(&self, to: NavTarget) -> Result<ListingView, CommandError> {
        sftp_navigate(&self.st, &self.id, to).await
    }

    async fn typed(&self, text: &str) -> Result<ListingView, CommandError> {
        self.go(NavTarget::Path { text: text.into() }).await
    }

    /// Opens the entry `name` of `view`.
    async fn enter(&self, view: &ListingView, name: &str) -> Result<ListingView, CommandError> {
        self.go(NavTarget::Entry {
            listing: view.listing,
            index: index(view, name),
        })
        .await
    }
}

fn index(view: &ListingView, name: &str) -> usize {
    view.entries
        .iter()
        .position(|entry| entry.name == name)
        .unwrap_or_else(|| panic!("no entry {name} in {view:?}"))
}

fn names(view: &ListingView) -> Vec<&str> {
    view.entries.iter().map(|e| e.name.as_str()).collect()
}

fn code<T: std::fmt::Debug>(result: Result<T, CommandError>) -> String {
    result.unwrap_err().code
}

/// Waits until the fake server says so.
async fn until(what: impl Fn() -> bool) {
    timeout(WAIT, async {
        while !what() {
            sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the server never got there");
}

async fn bounded<T>(work: impl Future<Output = T>) -> T {
    timeout(WAIT, work).await.expect("the command hangs")
}

#[tokio::test]
async fn open_shows_the_home_folder_and_remembers_the_folder() {
    let r = rig(tree()).await;
    let home = r.open().await;
    assert_eq!(home.path, HOME);
    assert_eq!(home.crumbs, ["/", "home", "user"]);
    assert_eq!(
        names(&home),
        ["docs", "notes.txt", "to_docs", "to_file", "to_nothing"]
    );
    assert!(!home.truncated);
    assert_eq!(home.left_out, 0);
    let value = serde_json::to_value(&home).unwrap();
    assert_eq!(value["leftOut"], 0);
    assert_eq!(value["truncated"], false);
    assert_eq!(
        value["entries"][1],
        json!({"name": "notes.txt", "kind": "file", "size": 5, "modified": MTIME})
    );
    assert_eq!(value["entries"][0]["kind"], "folder");
    assert_eq!(value["entries"][2]["kind"], "link");

    let docs = r.enter(&home, "docs").await.unwrap();
    assert_eq!(docs.path, "/home/user/docs");
    let again = r.open().await;
    assert_eq!(again.path, "/home/user/docs");
    assert!(again.listing != docs.listing && docs.listing != home.listing);

    // the remembered folder is gone: home
    r.control.take("/home/user/docs/a.txt");
    r.control.take("/home/user/docs");
    assert_eq!(r.open().await.path, HOME);
}

#[test]
fn navigation_targets_have_the_documented_wire_shapes() {
    for (wire, expected) in [
        (
            json!({"to": "entry", "listing": 3, "index": 4}),
            NavTarget::Entry {
                listing: 3,
                index: 4,
            },
        ),
        (json!({"to": "up"}), NavTarget::Up {}),
        (
            json!({"to": "crumb", "listing": 3, "index": 0}),
            NavTarget::Crumb {
                listing: 3,
                index: 0,
            },
        ),
        (json!({"to": "refresh"}), NavTarget::Refresh {}),
        (
            json!({"to": "path", "text": "a/b"}),
            NavTarget::Path { text: "a/b".into() },
        ),
    ] {
        assert_eq!(serde_json::from_value::<NavTarget>(wire).unwrap(), expected);
    }
    assert!(serde_json::from_value::<NavTarget>(json!({"to": "elsewhere"})).is_err());
}

#[tokio::test]
async fn entries_are_addressed_by_listing_and_index() {
    let r = rig(tree()).await;
    let home = r.open().await;
    let docs = r.enter(&home, "docs").await.unwrap();

    // the id of the listing before is no longer current
    assert_eq!(code(r.enter(&home, "docs").await), "listing_stale");
    let past = NavTarget::Entry {
        listing: docs.listing,
        index: docs.entries.len(),
    };
    assert_eq!(code(r.go(past).await), "listing_stale");
    assert_eq!(
        code(sftp_new_folder(&r.st, &r.id, home.listing, "x".into()).await),
        "listing_stale"
    );
    assert_eq!(
        code(sftp_rename(&r.st, &r.id, home.listing, 0, "x".into()).await),
        "listing_stale"
    );
    assert_eq!(
        code(sftp_rename(&r.st, &r.id, docs.listing, 1, "x".into()).await),
        "listing_stale"
    );
    assert!(r.control.changes().is_empty());
    // none of that replaced the shown listing
    assert_eq!(code(r.enter(&docs, "a.txt").await), "remote_not_a_folder");
    let home = r.go(NavTarget::Up {}).await.unwrap();

    // a file is not a folder, a link opens only when it points to one
    assert_eq!(
        code(r.enter(&home, "notes.txt").await),
        "remote_not_a_folder"
    );
    for name in ["to_file", "to_nothing"] {
        let error = r.enter(&home, name).await.unwrap_err();
        assert_eq!(error.code, "remote_not_a_folder", "{name}");
        assert_eq!(
            error.message,
            "This link does not point to a folder. Links are not downloaded."
        );
    }
    let linked = r.enter(&home, "to_docs").await.unwrap();
    assert_eq!(linked.path, "/home/user/to_docs");
    assert_eq!(names(&linked), ["a.txt"]);
}

#[tokio::test]
async fn up_crumb_refresh_and_typed_paths_move() {
    let r = rig(tree()).await;
    let home = r.open().await;
    let docs = r.enter(&home, "docs").await.unwrap();
    assert_eq!(r.go(NavTarget::Up {}).await.unwrap().path, HOME);

    let docs_again = r.typed("docs").await.unwrap();
    assert_eq!(docs_again.path, docs.path);
    let crumb = |listing, index| NavTarget::Crumb { listing, index };
    assert_eq!(code(r.go(crumb(docs.listing, 0)).await), "listing_stale");
    assert_eq!(
        code(r.go(crumb(docs_again.listing, 4)).await),
        "listing_stale"
    );
    let root = r.go(crumb(docs_again.listing, 0)).await.unwrap();
    assert_eq!((root.path.as_str(), root.crumbs.len()), ("/", 1));
    assert_eq!(r.go(NavTarget::Up {}).await.unwrap().path, "/");

    // a relative path starts at the shown folder
    assert_eq!(r.typed("home/user").await.unwrap().path, HOME);
    assert_eq!(
        r.typed("../user/docs").await.unwrap().path,
        "/home/user/docs"
    );
    let at_home = r.typed("/home").await.unwrap();
    assert_eq!(at_home.path, "/home");

    r.control.put_file("/home/new", b"x");
    let fresh = r.go(NavTarget::Refresh {}).await.unwrap();
    assert_eq!(names(&fresh), ["new", "user"]);
    assert!(fresh.listing != at_home.listing);

    assert_eq!(code(r.typed(&"a".repeat(4097)).await), "invalid_path");
    assert_eq!(code(r.typed("a\0").await), "invalid_path");
    assert_eq!(code(r.typed("/nowhere").await), "remote_not_found");
    // every refusal left the folder where it was
    assert_eq!(r.go(NavTarget::Refresh {}).await.unwrap().path, "/home");
}

#[tokio::test]
async fn a_newer_navigation_wins() {
    let mut fake = Fake::new()
        .file("/home/user/b/in_b", "")
        .behaviour(Behaviour::SlowListing(Duration::from_millis(100)));
    // read to its end (one entry per reply), `a` would take longer than the test waits
    for n in 0..200 {
        fake = fake.file(format!("/home/user/a/{n}"), "");
    }
    let r = rig(fake).await;
    r.open().await;
    let before = r.control.opened();
    let (first, second) = bounded(async {
        tokio::join!(r.typed("/home/user/a"), async {
            // the first read is under way
            until(|| r.control.opened() > before).await;
            r.typed("/home/user/b").await
        })
    })
    .await;
    assert_eq!(code(first), "cancelled");
    let second = second.unwrap();
    assert_eq!(second.path, "/home/user/b");
    // the held listing is the second one
    assert_eq!(code(r.enter(&second, "in_b").await), "remote_not_a_folder");
    // the cancelled read let go of its folder
    until(|| r.control.open_handles() == 0).await;
}

#[tokio::test]
async fn a_refused_folder_keeps_the_shown_listing() {
    let fake = tree()
        .dir("/home/user/secret")
        .mode("/home/user/secret", 0o000);
    let r = rig(fake).await;
    let home = r.open().await;
    assert_eq!(
        code(r.enter(&home, "secret").await),
        "remote_permission_denied"
    );
    // the listing and the remembered folder are still home
    assert_eq!(
        r.enter(&home, "docs").await.unwrap().path,
        "/home/user/docs"
    );
}

#[tokio::test]
async fn new_folder_and_rename_return_the_fresh_listing() {
    let r = rig(tree()).await;
    let home = r.open().await;
    let made = sftp_new_folder(&r.st, &r.id, home.listing, "fresh".into())
        .await
        .unwrap();
    assert_eq!(made.path, HOME);
    assert!(made.listing != home.listing);
    assert_eq!(made.entries[index(&made, "fresh")].kind, KindView::Folder);

    for (name, expected) in [("fresh", "name_exists"), ("a/b", "invalid_name")] {
        assert_eq!(
            code(sftp_new_folder(&r.st, &r.id, made.listing, name.into()).await),
            expected
        );
    }
    let notes = index(&made, "notes.txt");
    for (name, expected) in [("docs", "name_exists"), ("..", "invalid_name")] {
        assert_eq!(
            code(sftp_rename(&r.st, &r.id, made.listing, notes, name.into()).await),
            expected
        );
    }
    let renamed = sftp_rename(&r.st, &r.id, made.listing, notes, "todo.txt".into())
        .await
        .unwrap();
    assert!(renamed.listing != made.listing);
    assert!(names(&renamed).contains(&"todo.txt"));
    assert!(!names(&renamed).contains(&"notes.txt"));
    assert_eq!(
        r.control.changes(),
        ["mkdir /home/user/fresh", "rename /home/user/notes.txt"]
    );
}

#[tokio::test]
async fn a_change_overtaken_by_a_navigation_still_happens() {
    let fake = tree().behaviour(Behaviour::SlowListing(Duration::from_millis(100)));
    let r = rig(fake).await;
    let home = r.open().await;
    let (made, moved) = bounded(async {
        tokio::join!(
            sftp_new_folder(&r.st, &r.id, home.listing, "fresh".into()),
            async {
                until(|| !r.control.changes().is_empty()).await;
                r.typed("/home/user/docs").await
            }
        )
    })
    .await;
    assert_eq!(code(made), "cancelled");
    assert_eq!(moved.unwrap().path, "/home/user/docs");
    assert!(r.control.exists("/home/user/fresh"));
}

#[tokio::test]
async fn without_a_shell_the_commands_say_so() {
    let dir = tempfile::tempdir().unwrap();
    let st = AppState::open(Some(dir.path().to_path_buf()));
    let id = restored(&st);
    for (id, expected) in [
        (id.as_str(), "session_not_connected"),
        ("nope", "not_found"),
    ] {
        assert_eq!(code(sftp_open(&st, id).await), expected);
        assert_eq!(
            code(sftp_navigate(&st, id, NavTarget::Up {}).await),
            expected
        );
        assert_eq!(
            code(sftp_new_folder(&st, id, 1, "x".into()).await),
            expected
        );
        assert_eq!(code(sftp_rename(&st, id, 1, 0, "x".into()).await), expected);
    }
}

#[tokio::test]
async fn closing_the_tab_ends_a_running_command() {
    let r = rig(tree().behaviour(Behaviour::Stall(Op::Opendir))).await;
    let (open, ()) = bounded(async {
        tokio::join!(sftp_open(&r.st, &r.id), async {
            sleep(Duration::from_millis(50)).await;
            r.st.sessions.close(&r.id).unwrap();
        })
    })
    .await;
    assert_eq!(code(open), "sftp_session_ended");
    assert_eq!(code(sftp_open(&r.st, &r.id).await), "not_found");
}

#[tokio::test]
async fn the_end_of_a_session_drops_the_listing_and_keeps_the_folder() {
    let r = rig(tree()).await;
    let home = r.open().await;
    let docs = r.enter(&home, "docs").await.unwrap();
    let files = r.st.sessions.files_of(&r.id);
    files.session_ended();
    assert_eq!(code(sftp_open(&r.st, &r.id).await), "session_not_connected");

    // the next connection of the same tab
    let _control = attach(&r.st, &r.id, tree()).await;
    assert_eq!(code(r.enter(&docs, "a.txt").await), "listing_stale");
    let again = r.open().await;
    assert_eq!(again.path, "/home/user/docs");
    assert!(again.listing > docs.listing);
}

#[tokio::test]
async fn a_lost_channel_keeps_the_listing_until_a_new_one_is_open() {
    let r = rig(tree()).await;
    let home = r.open().await;
    r.control.cut();
    assert_eq!(code(bounded(r.enter(&home, "docs")).await), "sftp_lost");
    // no session behind this test that could open another channel
    assert_eq!(
        code(bounded(r.go(NavTarget::Refresh {})).await),
        "sftp_lost"
    );
    let _control = attach(&r.st, &r.id, tree()).await;
    assert_eq!(
        r.enter(&home, "docs").await.unwrap().path,
        "/home/user/docs"
    );
}

// ---------- the job queue ----------

const LOST: &str = "The file connection to the server was lost; try again to open a new one.";
const ENDED: &str = "The session has ended; reconnect the tab to work with files again.";

/// The names of the files in `folder`, sorted.
fn local_names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn local_part(folder: &Path) -> bool {
    local_names(folder)
        .iter()
        .any(|name| name.ends_with(".fernjo-part"))
}

fn remote_part(control: &Control) -> bool {
    control
        .paths()
        .iter()
        .any(|path| path.ends_with(b".fernjo-part"))
}

/// Waits until an upload's temporary file is there and its first write has reached a server that
/// stalls on it. The server says nothing then, so after the file this can only give the write
/// time; a cancel that came before it would find a server that still answers.
async fn stalled_write(control: &Control) {
    until(|| remote_part(control)).await;
    sleep(Duration::from_millis(200)).await;
}

/// A local file of `len` zero bytes (sparse where the file system can).
fn local_file(folder: &Path, name: &str, len: u64) -> PathBuf {
    let path = folder.join(name);
    std::fs::File::create(&path).unwrap().set_len(len).unwrap();
    path
}

fn delete_nothing() -> Work {
    Work::Delete {
        targets: Vec::new(),
    }
}

/// What a dialog that answers at once brings.
async fn picked<T>(chosen: T) -> Result<Option<T>, CommandError> {
    Ok(Some(chosen))
}

/// A dialog that must not be opened.
async fn unopened<T>() -> Result<Option<T>, CommandError> {
    panic!("the dialog was opened")
}

impl Rig {
    /// Downloads the entry `name` of `view` into `target`, as chosen in the dialog.
    async fn download(&self, view: &ListingView, name: &str, target: &Path) -> u64 {
        let indices = vec![index(view, name)];
        let target = picked(target.to_path_buf());
        sftp_download_to(&self.st, &self.id, view.listing, indices, target)
            .await
            .unwrap()
            .expect("a job")
    }

    /// Uploads `source` into the folder of `view`, as chosen in the dialog.
    async fn upload(&self, view: &ListingView, source: PathBuf) -> u64 {
        sftp_upload_paths(&self.st, &self.id, view.listing, picked(vec![source]))
            .await
            .unwrap()
            .expect("a job")
    }

    /// Deletes the entry `name` of `view`.
    fn delete(&self, view: &ListingView, name: &str) -> Result<u64, CommandError> {
        sftp_delete(&self.st, &self.id, view.listing, vec![index(view, name)])
    }

    fn files(&self) -> Arc<Files> {
        self.st.sessions.files_of(&self.id)
    }
}

#[tokio::test]
async fn a_download_reports_its_progress_and_result() {
    const LEN: u64 = 2 * 1024 * 1024;
    let fake = tree()
        .generated("/home/user/big", LEN)
        .behaviour(Behaviour::ShortReads(1024));
    let mut r = rig(fake).await;
    let home = r.open().await;
    let target = tempfile::tempdir().unwrap();
    let started = Instant::now();
    let id = r.download(&home, "big", target.path()).await;
    let done = r.events.job(id, "done").await;
    let took = started.elapsed();
    assert_eq!(
        done,
        json!({
            "id": id, "op": "download", "label": "Download big", "state": "done",
            "filesDone": 1, "filesTotal": 1, "bytesDone": LEN, "bytesTotal": LEN,
            "current": "", "error": null, "report": [], "moreLines": 0, "question": null,
        })
    );
    let states = r.events.states(id);
    assert_eq!(states[..2], ["waiting", "running"]);
    assert_eq!(states.iter().filter(|s| **s == "done").count(), 1);
    // 2048 replies, but progress at most every 250 ms (after the change to running)
    let running = states.iter().filter(|s| **s == "running").count();
    assert!(
        running as u128 <= 1 + took.as_millis() / 250,
        "{running} events in {took:?}"
    );
    let saved = std::fs::metadata(target.path().join("big")).unwrap();
    assert_eq!(saved.len(), LEN);

    // what the report says reaches the UI once the job is finished
    let indices = vec![index(&home, "to_file"), index(&home, "notes.txt")];
    let into = picked(target.path().to_path_buf());
    let id = sftp_download_to(&r.st, &r.id, home.listing, indices, into)
        .await
        .unwrap()
        .unwrap();
    let done = r.events.job(id, "done").await;
    assert_eq!(done["label"], "Download 2 items");
    assert_eq!(done["report"].as_array().unwrap().len(), 1, "{done}");
    for event in r.events.seen.iter().filter(|job| job["id"] == id) {
        assert!(
            event["state"] == "done" || event["report"] == json!([]),
            "{event}"
        );
    }
}

#[tokio::test]
async fn one_job_runs_at_a_time_and_101_waiting_is_refused() {
    let mut r = rig(tree().behaviour(Behaviour::Stall(Op::Lstat))).await;
    let home = r.open().await;
    let first = r.delete(&home, "notes.txt").unwrap();
    r.events.job(first, "running").await;
    let mut ids = vec![first];
    for _ in 0..100 {
        ids.push(r.delete(&home, "notes.txt").unwrap());
    }
    assert!(ids.windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!(code(r.delete(&home, "notes.txt")), "too_many_jobs");
    // the dialog commands are refused before their dialog opens
    let download = sftp_download_to(&r.st, &r.id, home.listing, vec![0], unopened());
    assert_eq!(code(download.await), "too_many_jobs");
    let upload = sftp_upload_paths(&r.st, &r.id, home.listing, unopened());
    assert_eq!(code(upload.await), "too_many_jobs");
    r.events.job(ids[100], "waiting").await;
    for job in &r.events.seen {
        assert!(job["id"] == first || job["state"] == "waiting", "{job}");
    }
    // a place gets free
    sftp_cancel(&r.st, &r.id, ids[100]).unwrap();
    r.delete(&home, "notes.txt").unwrap();
}

/// A download of `notes.txt` into a folder that has one, up to its question.
async fn asking(r: &mut Rig) -> (tempfile::TempDir, u64, u64) {
    let home = r.open().await;
    let target = tempfile::tempdir().unwrap();
    std::fs::write(target.path().join("notes.txt"), "mine").unwrap();
    let id = r.download(&home, "notes.txt", target.path()).await;
    let asked = r.events.question(id).await;
    assert_eq!(asked["state"], "running");
    let question = asked["question"]["id"].as_u64().unwrap();
    assert_eq!(
        asked["question"],
        json!({"id": question, "name": "notes.txt", "linkTarget": false})
    );
    (target, id, question)
}

#[tokio::test]
async fn an_overwrite_question_waits_for_the_answer() {
    let mut r = rig(tree()).await;
    let (target, id, question) = asking(&mut r).await;
    let kept = || std::fs::read_to_string(target.path().join("notes.txt")).unwrap();
    let skip = OverwriteAnswer::Skip;
    let answer = |job, question| sftp_answer(&r.st, &r.id, job, question, skip);
    assert_eq!(code(answer(id + 1, question)), "not_found");
    assert_eq!(code(answer(id, question + 1)), "not_found");
    assert_eq!(
        code(sftp_answer(&r.st, "nope", id, question, skip)),
        "not_found"
    );
    assert!(r.files().has_unfinished());
    assert_eq!(kept(), "mine");

    sftp_answer(&r.st, &r.id, id, question, skip).unwrap();
    assert_eq!(r.events.job(id, "running").await["question"], Value::Null);
    let done = r.events.job(id, "done").await;
    assert_eq!(done["report"].as_array().unwrap().len(), 1, "{done}");
    assert_eq!(done["question"], Value::Null);
    assert_eq!(kept(), "mine");
    assert_eq!(
        code(sftp_answer(&r.st, &r.id, id, question, skip)),
        "not_found"
    );

    // the next question has an id of its own
    let home = r.open().await;
    let id = r.download(&home, "notes.txt", target.path()).await;
    let next = r.events.question(id).await["question"]["id"]
        .as_u64()
        .unwrap();
    assert!(next != question);
    sftp_answer(&r.st, &r.id, id, next, OverwriteAnswer::Replace).unwrap();
    r.events.job(id, "done").await;
    assert_eq!(kept(), "hello");
}

/// The panel shows these messages as they are.
#[tokio::test]
async fn the_refusals_of_the_panel_are_sentences() {
    let mut r = rig(tree()).await;
    let (_target, id, question) = asking(&mut r).await;
    let skip = OverwriteAnswer::Skip;
    let job = "That transfer is not in the list any more.";
    for (refused, sentence) in [
        (sftp_answer(&r.st, &r.id, id + 1, question, skip), job),
        (
            sftp_answer(&r.st, &r.id, id, question + 1, skip),
            "That question is not open any more.",
        ),
        (sftp_cancel(&r.st, &r.id, 99), job),
    ] {
        assert_eq!(refused.unwrap_err().message, sentence);
    }
    let gone = sftp_cancel(&r.st, "gone", id).unwrap_err();
    assert_eq!(gone.message, "There is no such session.");
    let web = "https://example.invalid/file".parse().unwrap();
    let web = handlers::local_path(tauri_plugin_dialog::FilePath::Url(web)).unwrap_err();
    assert_eq!(web.message, "The chosen file is not a local file.");

    let files = r.files();
    files.session_ended();
    let shell = "The session is not connected; reconnect the tab to work with files.";
    let refused = sftp_open(&r.st, &r.id).await.unwrap_err();
    assert_eq!(refused.message, shell);
    // a command that has the panel already is refused with the same words
    let planned = files.look(|_| Ok(())).unwrap_err();
    assert_eq!(planned.message, shell);
}

#[tokio::test]
async fn a_file_dialog_says_what_it_does_and_names_the_server() {
    let r = rig(tree()).await;
    for (dialog, title) in [
        (
            FileDialog::Download,
            "Download from “127.0.0.1”: choose where to save",
        ),
        (
            FileDialog::UploadFiles,
            "Upload to “127.0.0.1”: choose files",
        ),
        (
            FileDialog::UploadFolder,
            "Upload to “127.0.0.1”: choose a folder",
        ),
    ] {
        assert_eq!(dialog_title(&r.st, &r.id, dialog), title);
        // two dialogs that could be taken for each other read differently
        let unknown = dialog_title(&r.st, "gone", dialog);
        assert_eq!(unknown, title.replace("“127.0.0.1”", "the server"));
    }
}

#[test]
fn a_dialog_title_takes_the_connections_name_cut_to_one_short_line() {
    let dir = tempfile::tempdir().unwrap();
    let st = AppState::open(Some(dir.path().to_path_buf()));
    let long = format!(
        "web
{}",
        "x".repeat(200)
    );
    let node = crate::commands::with_store(&st, |store| {
        Ok(store.create_connection(None, None, &long, fernjo_core::Protocol::Ssh, "h")?)
    })
    .unwrap();
    let channel = Channel::new(|_: InvokeResponseBody| Ok(()));
    let id = st
        .sessions
        .restore(&st, Target::Node(node), channel, 80, 24)
        .unwrap();
    let title = dialog_title(&st, &id, FileDialog::Download);
    let name = format!("web {}…", "x".repeat(56));
    assert_eq!(
        title,
        format!("Download from “{name}”: choose where to save")
    );
}

#[test]
fn both_file_dialogs_are_given_their_title() {
    // the handlers need an app, so the calls are pinned by their lines
    let set: Vec<&str> = include_str!("../sftp_commands.rs")
        .lines()
        .map(str::trim)
        .filter(|line| line.contains("set_title("))
        .collect();
    assert_eq!(
        set,
        [
            "let mut dialog = app.dialog().file().set_title(title);",
            "let dialog = app.dialog().file().set_title(title);",
        ]
    );
}

#[test]
fn overwrite_answers_and_upload_kinds_have_the_documented_wire_shapes() {
    for (wire, expected) in [
        ("replace", Overwrite::Replace),
        ("skip", Overwrite::Skip),
        ("replaceAll", Overwrite::ReplaceAll),
        ("skipAll", Overwrite::SkipAll),
        ("cancel", Overwrite::Cancel),
    ] {
        let answer: OverwriteAnswer = serde_json::from_value(json!(wire)).unwrap();
        assert_eq!(Overwrite::from(answer), expected, "{wire}");
    }
    assert!(serde_json::from_value::<OverwriteAnswer>(json!("all")).is_err());
    for (wire, expected) in [("files", UploadKind::Files), ("folder", UploadKind::Folder)] {
        let kind: UploadKind = serde_json::from_value(json!(wire)).unwrap();
        assert_eq!(kind, expected);
    }
}

#[tokio::test]
async fn cancel_ends_a_job_even_while_it_asks() {
    let mut r = rig(tree()).await;
    let (target, id, question) = asking(&mut r).await;
    let home = r.open().await;
    let waiting = r.download(&home, "docs", target.path()).await;
    r.events.job(waiting, "waiting").await;
    // a waiting job is cancelled at once and never runs
    sftp_cancel(&r.st, &r.id, waiting).unwrap();
    r.events.job(waiting, "cancelled").await;

    sftp_cancel(&r.st, &r.id, id).unwrap();
    let ended = r.events.job(id, "cancelled").await;
    assert_eq!(ended["question"], Value::Null);
    assert_eq!(ended["error"], Value::Null);
    let late = sftp_answer(&r.st, &r.id, id, question, OverwriteAnswer::Replace);
    assert_eq!(code(late), "not_found");
    assert_eq!(local_names(target.path()), ["notes.txt"]);
    // a finished job stays as it is, an unknown one is not found
    sftp_cancel(&r.st, &r.id, id).unwrap();
    assert_eq!(code(sftp_cancel(&r.st, &r.id, 99)), "not_found");
    assert_eq!(code(sftp_cancel(&r.st, "nope", id)), "not_found");
    assert_eq!(r.events.states(waiting), ["waiting", "cancelled"]);

    // "cancel" as the answer ends the job as well
    let (_target, id, question) = asking(&mut r).await;
    sftp_answer(&r.st, &r.id, id, question, OverwriteAnswer::Cancel).unwrap();
    r.events.job(id, "cancelled").await;
}

/// Nothing is asked of the server while a question is open, so only the channel itself can tell.
#[tokio::test]
async fn a_channel_lost_while_a_question_is_open_ends_every_job() {
    let mut r = rig(tree()).await;
    let (target, id, question) = asking(&mut r).await;
    let home = r.open().await;
    let waiting = r.download(&home, "docs", target.path()).await;
    r.events.job(waiting, "waiting").await;
    r.control.cut();
    for job in [id, waiting] {
        let failed = r.events.job(job, "failed").await;
        assert_eq!(failed["error"], LOST);
        assert_eq!(failed["question"], Value::Null);
    }
    assert!(!r.events.states(id).contains(&"cancelled"));
    let late = sftp_answer(&r.st, &r.id, id, question, OverwriteAnswer::Replace);
    assert_eq!(code(late), "not_found");
    assert_eq!(local_names(target.path()), ["notes.txt"]);
    assert!(!r.files().has_unfinished());
}

#[tokio::test]
async fn a_lost_channel_ends_every_job() {
    let mut r = rig(tree().behaviour(Behaviour::Stall(Op::Lstat))).await;
    let home = r.open().await;
    let ids: Vec<u64> = (0..3)
        .map(|_| r.delete(&home, "notes.txt").unwrap())
        .collect();
    r.events.job(ids[0], "running").await;
    r.control.cut();
    for id in &ids {
        let failed = r.events.job(*id, "failed").await;
        assert_eq!(failed["error"], LOST);
    }
    // the others never ran
    assert_eq!(r.events.states(ids[2]), ["waiting", "failed"]);

    // the next command opens a new channel
    let _control = attach(&r.st, &r.id, tree()).await;
    let home = r.open().await;
    let id = r.delete(&home, "notes.txt").unwrap();
    r.events.job(id, "done").await;
    // the session itself did not end, so nothing counts as cut off by it
    assert!(!r.files().session_ended());
}

#[tokio::test]
async fn clear_finished_removes_only_finished_jobs() {
    let mut r = rig(tree().behaviour(Behaviour::Stall(Op::Remove))).await;
    let home = r.open().await;
    let target = tempfile::tempdir().unwrap();
    let done = r.download(&home, "notes.txt", target.path()).await;
    r.events.job(done, "done").await;
    let running = r.delete(&home, "notes.txt").unwrap();
    let waiting = r.delete(&home, "docs").unwrap();
    r.events.job(running, "running").await;
    assert_eq!(sftp_clear_finished(&r.st, &r.id).unwrap(), [done]);
    assert!(sftp_clear_finished(&r.st, &r.id).unwrap().is_empty());
    assert_eq!(code(sftp_cancel(&r.st, &r.id, done)), "not_found");
    sftp_cancel(&r.st, &r.id, waiting).unwrap();
    assert_eq!(sftp_clear_finished(&r.st, &r.id).unwrap(), [waiting]);
    assert_eq!(code(sftp_clear_finished(&r.st, "nope")), "not_found");
    sftp_cancel(&r.st, &r.id, running).unwrap();
}

#[tokio::test]
async fn at_most_100_finished_jobs_are_kept() {
    let mut r = rig(tree().behaviour(Behaviour::Stall(Op::Lstat))).await;
    let home = r.open().await;
    let first = r.delete(&home, "notes.txt").unwrap();
    r.events.job(first, "running").await;
    let mut ids = Vec::new();
    for _ in 0..100 {
        ids.push(r.delete(&home, "notes.txt").unwrap());
    }
    for id in &ids {
        sftp_cancel(&r.st, &r.id, *id).unwrap();
    }
    let extra = r.delete(&home, "notes.txt").unwrap();
    sftp_cancel(&r.st, &r.id, extra).unwrap();
    // 101 finished: the oldest one is gone
    let kept = sftp_clear_finished(&r.st, &r.id).unwrap();
    assert_eq!(kept.len(), 100);
    assert_eq!(kept.first(), Some(&ids[1]));
    assert_eq!(kept.last(), Some(&extra));
    sftp_cancel(&r.st, &r.id, first).unwrap();
}

#[tokio::test]
async fn delete_runs_as_a_job() {
    let mut r = rig(tree()).await;
    let home = r.open().await;
    let docs = index(&home, "docs");
    let notes = index(&home, "notes.txt");
    let past = home.entries.len();
    for indices in [vec![past], vec![docs, past], Vec::new()] {
        assert_eq!(
            code(sftp_delete(&r.st, &r.id, home.listing, indices)),
            "listing_stale"
        );
    }
    assert_eq!(
        code(sftp_delete(&r.st, &r.id, home.listing + 1, vec![docs])),
        "listing_stale"
    );
    assert!(r.control.changes().is_empty());

    let id = sftp_delete(&r.st, &r.id, home.listing, vec![docs, notes, docs]).unwrap();
    let done = r.events.job(id, "done").await;
    assert_eq!(done["op"], "delete");
    assert_eq!(done["label"], "Delete 2 items");
    assert_eq!(done["filesDone"], 3);
    assert_eq!(done["filesTotal"], 3);
    assert_eq!(done["report"], json!([]));
    assert!(!r.control.exists("/home/user/docs"));
    assert!(!r.control.exists("/home/user/notes.txt"));
    // the listing is still the one the panel shows
    assert_eq!(code(r.enter(&home, "docs").await), "remote_not_found");
}

#[tokio::test]
async fn a_job_does_not_cancel_a_running_read() {
    let fake = tree().behaviour(Behaviour::SlowListing(Duration::from_millis(50)));
    let mut r = rig(fake).await;
    let home = r.open().await;
    let before = r.control.opened();
    let (read, id) = bounded(async {
        tokio::join!(r.typed("/home/user/docs"), async {
            until(|| r.control.opened() > before).await;
            r.delete(&home, "notes.txt").unwrap()
        })
    })
    .await;
    assert_eq!(read.unwrap().path, "/home/user/docs");
    r.events.job(id, "done").await;
}

#[tokio::test]
async fn a_session_with_unfinished_jobs_does_not_end_cleanly() {
    let mut r = rig(tree().behaviour(Behaviour::Stall(Op::Lstat))).await;
    let home = r.open().await;
    let running = r.delete(&home, "notes.txt").unwrap();
    let waiting = r.delete(&home, "docs").unwrap();
    r.events.job(running, "running").await;
    let files = r.files();
    assert!(files.has_unfinished());
    assert!(files.session_ended());
    // the waiting job ends at once, the running one when its engine returns
    r.events.job(waiting, "failed").await;
    r.events
        .wait(|job| job["id"] == running && job["state"] == "failed")
        .await;
    for job in r.events.seen.iter().filter(|job| job["state"] == "failed") {
        assert_eq!(job["error"], ENDED);
    }
    assert!(!files.has_unfinished());
    // nothing runs any more: the next end is clean
    assert!(!files.session_ended());

    // the finished jobs stay listed across the reconnect, and new ones run
    let _control = attach(&r.st, &r.id, tree()).await;
    let home = r.open().await;
    let id = r.delete(&home, "notes.txt").unwrap();
    r.events.job(id, "done").await;
    assert!(!files.has_unfinished());
    assert!(!files.session_ended());
    assert_eq!(
        sftp_clear_finished(&r.st, &r.id).unwrap(),
        [running, waiting, id]
    );
}

#[tokio::test]
async fn a_job_lost_to_an_ending_session_makes_the_end_unclean() {
    let mut r = rig(tree().behaviour(Behaviour::Stall(Op::Lstat))).await;
    let home = r.open().await;
    let running = r.delete(&home, "notes.txt").unwrap();
    let waiting = r.delete(&home, "docs").unwrap();
    r.events.job(running, "running").await;
    // the channel goes before the shell's end has arrived
    let files = r.files();
    files.pretend_ending(true);
    r.control.cut();
    for id in [running, waiting] {
        assert_eq!(r.events.job(id, "failed").await["error"], ENDED);
    }
    assert!(!files.has_unfinished());
    assert!(files.session_ended(), "something was cut off");
    assert!(!files.session_ended(), "and only that connection");
}

/// The channel closes first and is noticed first, but the session ends before the engine has
/// returned: the end of the session is why the job failed.
#[tokio::test]
async fn a_session_that_ends_after_the_channel_was_lost_gives_the_job_its_reason() {
    let mut r = rig(tree()).await;
    let (_target, id, _question) = asking(&mut r).await;
    let files = r.files();
    let returning = files.hold_returning().await;
    r.control.cut();
    // the question goes when the lost channel is noticed
    r.events
        .wait(|job| job["id"] == id && job["question"].is_null())
        .await;
    assert!(files.session_ended(), "something was cut off");
    drop(returning);
    assert_eq!(r.events.job(id, "failed").await["error"], ENDED);
    assert!(!files.has_unfinished());
}

#[tokio::test]
async fn closing_a_tab_ends_a_read_while_a_transfer_cleans_up() {
    // neither the upload's clean-up nor the read is ever answered
    let r = rig(tree().behaviour(Behaviour::StallWriteAt(0))).await;
    let home = r.open().await;
    r.upload(&home, local_file(r.dir.path(), "up", 1024)).await;
    stalled_write(&r.control).await;
    let started = Instant::now();
    let (read, ()) = bounded(async {
        tokio::join!(r.go(NavTarget::Refresh {}), async {
            sleep(Duration::from_millis(50)).await;
            r.st.sessions.close(&r.id).unwrap();
        })
    })
    .await;
    assert_eq!(code(read), "sftp_session_ended");
    assert!(
        started.elapsed() < Duration::from_millis(1500),
        "the read waited for the clean-up"
    );
}

#[tokio::test]
async fn closing_a_tab_removes_the_temporary_file() {
    // a download that waits for the server
    let fake = tree()
        .generated("/home/user/big", 1024 * 1024)
        .behaviour(Behaviour::StallReadAt(64 * 1024));
    let r = rig(fake).await;
    let home = r.open().await;
    let target = tempfile::tempdir().unwrap();
    r.download(&home, "big", target.path()).await;
    until(|| local_part(target.path())).await;
    r.st.sessions.close(&r.id).unwrap();
    timeout(Duration::from_secs(2), until(|| !local_part(target.path())))
        .await
        .expect("the temporary file stayed");
    assert!(local_names(target.path()).is_empty());

    // an upload under way: the server is told to remove its temporary file
    let mut r = rig(tree().behaviour(Behaviour::CountWrites)).await;
    let home = r.open().await;
    let source = local_file(r.dir.path(), "up", 256 * 1024 * 1024);
    let id = r.upload(&home, source).await;
    until(|| r.control.written_bytes() > 0).await;
    assert!(remote_part(&r.control));
    let files = r.files();
    r.st.sessions.close(&r.id).unwrap();
    // the tab is gone at once, and takes nothing more
    assert_eq!(code(sftp_cancel(&r.st, &r.id, id)), "not_found");
    let session = files.session_number();
    assert_eq!(
        code(files.enqueue(session, delete_nothing())),
        "sftp_session_ended"
    );
    timeout(Duration::from_secs(2), until(|| !remote_part(&r.control)))
        .await
        .expect("the temporary file stayed on the server");
    assert!(!r.control.exists("/home/user/up"), "the upload went on");
    until(|| !files.has_unfinished()).await;
    // a closed tab is silent
    while let Ok(job) = r.events.rx.try_recv() {
        assert!(
            job["state"] == "waiting" || job["state"] == "running",
            "{job}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn close_all_and_wait_waits_for_the_clean_up() {
    let fake = tree()
        .behaviour(Behaviour::CountWrites)
        .behaviour(Behaviour::SlowRemove(Duration::from_millis(300)));
    let r = rig(fake).await;
    let home = r.open().await;
    let source = local_file(r.dir.path(), "up", 256 * 1024 * 1024);
    r.upload(&home, source).await;
    until(|| r.control.written_bytes() > 0).await;
    let files = r.files();
    // closed just before the app quits
    r.st.sessions.close(&r.id).unwrap();
    let started = Instant::now();
    r.st.sessions.close_all_and_wait();
    assert!(started.elapsed() >= Duration::from_millis(300));
    assert!(!files.has_unfinished());
    assert!(!remote_part(&r.control));
}

#[tokio::test(flavor = "multi_thread")]
async fn close_all_and_wait_is_bounded() {
    // the server never answers a write, nor anything after it
    let r = rig(tree().behaviour(Behaviour::StallWriteAt(0))).await;
    let home = r.open().await;
    let source = local_file(r.dir.path(), "up", 1024 * 1024);
    r.upload(&home, source).await;
    stalled_write(&r.control).await;
    let files = r.files();
    let started = Instant::now();
    r.st.sessions.close_all_and_wait();
    let took = started.elapsed();
    assert!(took >= Duration::from_millis(1900), "{took:?}");
    assert!(took <= Duration::from_secs(3), "{took:?}");
    assert_eq!(r.st.sessions.len(), 0);
    // the channel was closed, so the stuck job ends long before its request times out
    until(|| !files.has_unfinished()).await;
    // with nothing left, there is nothing to wait for
    let started = Instant::now();
    r.st.sessions.close_all_and_wait();
    assert!(started.elapsed() < Duration::from_millis(500));
}

#[tokio::test]
async fn a_cancelled_dialog_starts_nothing() {
    let mut r = rig(tree()).await;
    let home = r.open().await;
    let last = || r.st.last_download_dir.lock().unwrap().clone();
    let nothing = async { Ok(None) };
    let download = sftp_download_to(&r.st, &r.id, home.listing, vec![0], nothing);
    assert_eq!(download.await.unwrap(), None);
    for chosen in [None, Some(Vec::new())] {
        let dialog = async { Ok(chosen) };
        let upload = sftp_upload_paths(&r.st, &r.id, home.listing, dialog);
        assert_eq!(upload.await.unwrap(), None);
    }
    assert_eq!(last(), None);
    assert!(!r.files().has_unfinished());
    assert!(r.events.rx.try_recv().is_err());

    // a chosen folder is where the next dialog starts
    let target = tempfile::tempdir().unwrap();
    let id = r.download(&home, "notes.txt", target.path()).await;
    assert_eq!(last().as_deref(), Some(target.path()));
    r.events.job(id, "done").await;
}

#[tokio::test]
async fn a_refused_request_never_opens_the_dialog() {
    let r = rig(tree()).await;
    let home = r.open().await;
    let past = vec![home.entries.len()];
    for (listing, indices) in [
        (home.listing + 1, vec![0]),
        (home.listing, past),
        (home.listing, Vec::new()),
    ] {
        let download = sftp_download_to(&r.st, &r.id, listing, indices, unopened());
        assert_eq!(code(download.await), "listing_stale");
    }
    let upload = sftp_upload_paths(&r.st, &r.id, home.listing + 1, unopened());
    assert_eq!(code(upload.await), "listing_stale");
}

/// The panel moves while a dialog is open, as when a finished job refreshes it: the job still
/// goes where it was asked to.
#[tokio::test]
async fn a_job_keeps_what_the_panel_showed_before_the_dialog() {
    let mut r = rig(tree()).await;
    let home = r.open().await;
    let source = local_file(r.dir.path(), "up", 3);
    let (answer, dialog) = tokio::sync::oneshot::channel();
    let upload = sftp_upload_paths(&r.st, &r.id, home.listing, async { Ok(dialog.await.ok()) });
    tokio::pin!(upload);
    assert!(
        timeout(Duration::from_millis(50), &mut upload)
            .await
            .is_err()
    );
    let docs = r.enter(&home, "docs").await.unwrap();
    assert!(docs.listing != home.listing);
    answer.send(vec![source]).unwrap();
    let id = bounded(upload).await.unwrap().unwrap();
    r.events.job(id, "done").await;
    assert!(r.control.exists("/home/user/up"));
    assert!(!r.control.exists("/home/user/docs/up"));
}

#[tokio::test]
async fn a_job_stays_with_the_session_it_was_chosen_in() {
    let r = rig(tree()).await;
    let home = r.open().await;
    let files = r.files();
    let session = files.session_number();
    let source = local_file(r.dir.path(), "up", 3);
    let target = tempfile::tempdir().unwrap();
    let (upload_answer, upload_dialog) = tokio::sync::oneshot::channel();
    let (download_answer, download_dialog) = tokio::sync::oneshot::channel();
    let upload = sftp_upload_paths(&r.st, &r.id, home.listing, async {
        Ok(upload_dialog.await.ok())
    });
    let download = sftp_download_to(&r.st, &r.id, home.listing, vec![0], async {
        Ok(download_dialog.await.ok())
    });
    tokio::pin!(upload, download);
    let soon = Duration::from_millis(50);
    assert!(timeout(soon, &mut upload).await.is_err());
    assert!(timeout(soon, &mut download).await.is_err());

    // the tab disconnects and connects again while the dialogs are open
    files.session_ended();
    assert_eq!(
        code(files.enqueue(session, delete_nothing())),
        "sftp_session_ended"
    );
    let control = attach(&r.st, &r.id, tree()).await;
    upload_answer.send(vec![source]).unwrap();
    download_answer.send(target.path().to_path_buf()).unwrap();
    // the old choice never reaches the new connection
    assert_eq!(code(bounded(upload).await), "sftp_session_ended");
    assert_eq!(code(bounded(download).await), "sftp_session_ended");
    assert!(!files.has_unfinished());
    assert!(control.changes().is_empty());
    assert!(local_names(target.path()).is_empty());
}

#[tokio::test]
async fn without_a_shell_no_job_starts() {
    let dir = tempfile::tempdir().unwrap();
    let st = AppState::open(Some(dir.path().to_path_buf()));
    let id = restored(&st);
    for (id, expected) in [
        (id.as_str(), "session_not_connected"),
        ("nope", "not_found"),
    ] {
        assert_eq!(code(sftp_delete(&st, id, 1, vec![0])), expected);
        let download = sftp_download_to(&st, id, 1, vec![0], unopened());
        assert_eq!(code(download.await), expected);
        let upload = sftp_upload_paths(&st, id, 1, unopened());
        assert_eq!(code(upload.await), expected);
    }
    // jobs can be answered, cancelled and cleared without a shell
    assert_eq!(code(sftp_cancel(&st, &id, 1)), "not_found");
    assert_eq!(
        code(sftp_answer(&st, &id, 1, 1, OverwriteAnswer::Skip)),
        "not_found"
    );
    assert!(sftp_clear_finished(&st, &id).unwrap().is_empty());
}

#[tokio::test]
async fn an_overtaken_read_does_not_wait_for_the_channel() {
    let r = rig(tree()).await;
    let home = r.open().await;
    r.control.cut();
    assert_eq!(
        code(bounded(r.go(NavTarget::Refresh {})).await),
        "sftp_lost"
    );
    let files = r.files();
    // somebody else is opening the channel
    let opening = files.hold_opening().await;
    let soon = Duration::from_millis(50);

    let first = sftp_open(&r.st, &r.id);
    tokio::pin!(first);
    assert!(timeout(soon, &mut first).await.is_err(), "it waits");
    let second = r.go(NavTarget::Refresh {});
    tokio::pin!(second);
    assert!(timeout(soon, &mut second).await.is_err(), "it waits");
    assert_eq!(code(bounded(first).await), "cancelled");

    let notes = index(&home, "notes.txt");
    let rename = sftp_rename(&r.st, &r.id, home.listing, notes, "todo.txt".into());
    tokio::pin!(rename);
    assert!(timeout(soon, &mut rename).await.is_err(), "it waits");
    assert_eq!(code(bounded(second).await), "cancelled");
    // a change is not given up for a newer command
    let third = r.go(NavTarget::Refresh {});
    tokio::pin!(third);
    assert!(timeout(soon, &mut third).await.is_err(), "it waits");
    assert!(timeout(soon, &mut rename).await.is_err(), "it still waits");

    let control = attach(&r.st, &r.id, tree()).await;
    drop(opening);
    let (renamed, third) = bounded(async { tokio::join!(rename, third) }).await;
    assert_eq!(code(renamed), "cancelled");
    third.unwrap();
    assert!(control.exists("/home/user/todo.txt"));

    // the end of the session is the reason, not a newer command
    control.cut();
    assert_eq!(
        code(bounded(r.go(NavTarget::Refresh {})).await),
        "sftp_lost"
    );
    let opening = files.hold_opening().await;
    let read = r.go(NavTarget::Refresh {});
    tokio::pin!(read);
    assert!(timeout(soon, &mut read).await.is_err(), "it waits");
    files.session_ended();
    assert_eq!(code(bounded(read).await), "sftp_session_ended");
    drop(opening);
}

/// A drop that is refused is still there for the folder the panel shows then.
#[tokio::test]
async fn a_refused_upload_keeps_the_drop() {
    let mut r = rig(tree()).await;
    let home = r.open().await;
    let source = local_file(r.dir.path(), "up", 3);
    let drop_id = r.st.file_drop.put(vec![source], std::time::Instant::now());
    let stale = sftp_upload_dropped(&r.st, &r.id, home.listing + 1, drop_id);
    assert_eq!(code(stale.await), "listing_stale");
    let unknown = sftp_upload_dropped(&r.st, "nope", home.listing, drop_id);
    assert_eq!(code(unknown.await), "not_found");

    let id = sftp_upload_dropped(&r.st, &r.id, home.listing, drop_id)
        .await
        .unwrap();
    r.events.job(id, "done").await;
    assert!(r.control.exists("/home/user/up"));

    // and then it is used up
    let again = sftp_upload_dropped(&r.st, &r.id, home.listing, drop_id).await;
    let again = again.unwrap_err();
    assert_eq!(again.code, "drop_expired");
    assert_eq!(
        again.message,
        "That drop is no longer available. Drop the files again."
    );
}

/// The webview chooses no local path: every command of the file panel takes only ids, numbers,
/// indices and fixed words.
#[test]
fn no_sftp_command_takes_a_local_path() {
    // split so that this file's own text cannot match
    const ATTR: &str = concat!("#[tauri::", "command");
    let source = include_str!("../sftp_commands.rs").replace("\r\n", "\n");
    let source = source.lines().map(str::trim).collect::<Vec<_>>().join("\n");
    let mut commands = Vec::new();
    // only an attribute at the start of a line counts, not one named in a comment
    for after in source.split(&format!("\n{ATTR}")).skip(1) {
        let signature = after.split(" {\n").next().unwrap();
        let (_, from_name) = signature.split_once("fn ").unwrap();
        let (name, rest) = from_name.split_once('(').unwrap();
        commands.push(name.to_string());
        assert!(!rest.contains("Path"), "{name}: {rest}");
        let (parameters, _) = rest.rsplit_once(") ->").unwrap();
        for parameter in split_parameters(parameters) {
            let (arg, kind) = parameter.split_once(": ").unwrap();
            let allowed = match kind {
                "String" => matches!(arg, "id" | "name"),
                "State<'_, AppState>"
                | "AppHandle"
                | "u64"
                | "usize"
                | "Vec<usize>"
                | "NavTarget"
                | "OverwriteAnswer"
                | "UploadKind" => true,
                _ => false,
            };
            assert!(allowed, "{name}: {arg}: {kind}");
        }
    }
    assert_eq!(commands.len(), 11, "{commands:?}");

    // the one text that is a path is a remote one: `NavTarget::Path`
    let (_, rest) = source.split_once("pub enum NavTarget {").unwrap();
    let (variants, _) = rest.split_once("\n}").unwrap();
    let texts: Vec<&str> = variants
        .lines()
        .map(str::trim)
        .filter(|line| line.contains("String"))
        .collect();
    assert_eq!(texts, ["Path { text: String },"]);
}

/// The parameters of a signature (a comma inside `<>` does not separate them).
fn split_parameters(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut depth, mut start) = (0_i32, 0);
    for (at, c) in text.char_indices() {
        match c {
            '<' => depth += 1,
            '>' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(text[start..at].trim());
                start = at + 1;
            }
            _ => {}
        }
    }
    parts.push(text[start..].trim());
    parts.retain(|part| !part.is_empty());
    parts
}
