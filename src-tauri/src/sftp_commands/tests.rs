//! Tests of the file panel commands against the in-process fake SFTP server of `fernjo-ssh`: no
//! SSH connection, a client attached to a restored session.

use std::future::Future;
use std::time::Duration;

use serde_json::json;
use tauri::ipc::{Channel, InvokeResponseBody};
use tokio::time::{sleep, timeout};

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
    let target = Target::Quick(fernjo_core::parse_quick("u@127.0.0.1:1").unwrap());
    let channel = Channel::new(|_: InvokeResponseBody| Ok(()));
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

struct Rig {
    _dir: tempfile::TempDir,
    st: AppState,
    id: String,
    control: Control,
}

async fn rig(fake: Fake) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let st = AppState::open(Some(dir.path().to_path_buf()));
    let id = restored(&st);
    let control = attach(&st, &id, fake).await;
    Rig {
        _dir: dir,
        st,
        id,
        control,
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
    r.enter(&docs, "a.txt").await.unwrap_err();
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
