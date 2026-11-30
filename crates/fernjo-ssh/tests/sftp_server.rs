//! SFTP against the OpenSSH test server. Skips without `FERNJO_TEST_SSH_ADDR` (fails with `CI`
//! set), see `support`.

mod sftp_support;
mod support;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use fernjo_ssh::sftp::{
    Cancel, Ending, EntryKind, JobHooks, Overwrite, RemotePath, SftpClient, SftpError, SftpOptions,
    delete, download, upload,
};
use fernjo_ssh::{CloseReason, ConnectParams, Credential, HostKeyDecision, Session, SessionEvent};
use secrecy::SecretString;
use sftp_support::Hooks;
use support::{ScriptedInteraction, TestServer};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};

const WAIT: Duration = Duration::from_secs(10);

/// Connects to `host:port` as the test user and opens SFTP. The events are returned undrained.
async fn open(
    server: &TestServer,
    host: &str,
    port: u16,
) -> (Session, mpsc::Receiver<SessionEvent>, SftpClient) {
    let dir = tempfile::tempdir().unwrap();
    let mut params = ConnectParams::new(host, port, dir.path().join("kh"));
    params.username = Some(server.user.clone());
    params.credential = Some(Credential::Password(SecretString::from(
        server.password.clone(),
    )));
    let interaction = Arc::new(ScriptedInteraction::new().host_key(HostKeyDecision::TrustOnce));
    let (session, mut rx) = timeout(WAIT, Session::connect(params, interaction))
        .await
        .expect("connect timed out")
        .expect("connect failed");
    // The shell's greeting is taken while the channel opens.
    let opener = session.sftp_opener();
    let mut opening = std::pin::pin!(timeout(WAIT, opener.open(SftpOptions::default())));
    let client = loop {
        tokio::select! {
            client = &mut opening => break client,
            event = rx.recv() => assert!(
                matches!(event, Some(SessionEvent::Output(_))),
                "the session ended while SFTP opened: {event:?}"
            ),
        }
    };
    let client = client.expect("open timed out").expect("open failed");
    (session, rx, client)
}

/// Takes the session's events for the rest of the test: output that nobody takes holds up the
/// whole connection. Resolves with the reason the session ended.
fn drain(mut rx: mpsc::Receiver<SessionEvent>) -> JoinHandle<Option<CloseReason>> {
    tokio::spawn(async move {
        while let Some(event) = rx.recv().await {
            if let SessionEvent::Closed(reason) = event {
                return Some(reason);
            }
        }
        None
    })
}

#[tokio::test]
async fn lists_the_home_folder() {
    let Some(server) = support::server() else {
        return;
    };
    let (_session, rx, client) = open(&server, &server.host, server.port).await;
    drain(rx);
    let home = timeout(WAIT, client.home())
        .await
        .expect("home timed out")
        .unwrap();
    assert!(home.as_bytes().starts_with(b"/"), "{home:?}");
    let listing = timeout(WAIT, client.list(&home))
        .await
        .expect("list timed out")
        .unwrap();
    assert_eq!(listing.path, home);
    assert!(!listing.truncated);
    assert_eq!(listing.left_out, 0);
}

/// Waits until something is at `path`: a command typed into the shell takes its time.
async fn appears(client: &SftpClient, path: &RemotePath) {
    timeout(WAIT, async {
        while client.lstat(path).await.expect("lstat failed").is_none() {
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{} did not appear", path.display()));
}

#[tokio::test]
async fn new_folder_rename_and_delete_work() {
    let Some(server) = support::server() else {
        return;
    };
    let (session, rx, client) = open(&server, &server.host, server.port).await;
    drain(rx);
    let home = client.home().await.unwrap();
    // The server is shared by the tests of one run and may outlive it.
    let unique = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
    let base = format!("ops-{unique}");
    client.create_folder(&home, &base).await.unwrap();
    let base = home.join(base.as_bytes()).unwrap();
    for name in ["first", "keep"] {
        client.create_folder(&base, name).await.unwrap();
    }
    assert_eq!(
        client.create_folder(&base, "first").await,
        Err(SftpError::NameExists)
    );
    let first = base.join(b"first").unwrap();
    assert_eq!(
        client.rename(&first, "keep").await,
        Err(SftpError::NameExists)
    );
    client.rename(&first, "tree with é").await.unwrap();
    assert_eq!(client.lstat(&first).await.unwrap(), None);
    let tree = base.join("tree with é".as_bytes()).unwrap();
    client.create_folder(&tree, "inner").await.unwrap();
    let inner = tree.join(b"inner").unwrap();
    client.create_folder(&inner, "deeper").await.unwrap();
    let command = format!(
        "cd '{}' && echo kept > keep/file && echo x > 'tree with é/inner/file' \
         && ln -s ../keep 'tree with é/folder-link' \
         && ln -s ../../keep/file 'tree with é/inner/file-link' && touch done\n",
        String::from_utf8(base.as_bytes().to_vec()).unwrap()
    );
    session.write(command.into_bytes()).await.unwrap();
    appears(&client, &base.join(b"done").unwrap()).await;
    let kept = base.join(b"keep").unwrap().join(b"file").unwrap();
    let link = tree.join(b"folder-link").unwrap();
    assert_eq!(
        client.lstat(&link).await.unwrap().map(|s| s.kind),
        Some(EntryKind::Link)
    );
    assert_eq!(client.list(&kept).await.unwrap_err(), SftpError::NotAFolder);

    let hooks = Hooks::new();
    let outcome = timeout(WAIT, delete(&client, std::slice::from_ref(&tree), &hooks))
        .await
        .expect("delete timed out");

    assert_eq!(outcome.ending, Ending::Done);
    assert_eq!(outcome.report.lines, Vec::<String>::new());
    assert_eq!(client.lstat(&tree).await.unwrap(), None);
    // The links went, what they pointed to stayed.
    assert!(client.lstat(&kept).await.unwrap().is_some());
    let outcome = timeout(WAIT, delete(&client, std::slice::from_ref(&base), &hooks))
        .await
        .expect("delete timed out");
    assert_eq!(outcome.ending, Ending::Done);
    assert_eq!(outcome.report.lines, Vec::<String>::new());
    assert_eq!(client.lstat(&base).await.unwrap(), None);
}

/// Passes one connection on to the test server until it is aborted, which cuts it.
async fn proxy(target: String) -> (u16, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let task = tokio::spawn(async move {
        let (mut near, _) = listener.accept().await.unwrap();
        let mut far = TcpStream::connect(target).await.unwrap();
        // Ends with an error or the connection; either way this task is done.
        let _ = tokio::io::copy_bidirectional(&mut near, &mut far).await;
    });
    (port, task)
}

#[tokio::test]
async fn a_cut_connection_loses_the_client() {
    let Some(server) = support::server() else {
        return;
    };
    let (port, proxy) = proxy(server.addr.clone()).await;
    let (_session, rx, client) = open(&server, "127.0.0.1", port).await;
    let ended = drain(rx);
    timeout(WAIT, client.home())
        .await
        .expect("home timed out")
        .unwrap();

    proxy.abort();
    let error = timeout(WAIT, client.home())
        .await
        .expect("the request still waits")
        .expect_err("a request succeeded without a connection");
    assert!(error.is_lost(), "{error:?}");
    timeout(WAIT, client.closed())
        .await
        .expect("the client was not freed");
    let reason = timeout(WAIT, ended)
        .await
        .expect("the session did not end")
        .unwrap();
    assert_eq!(reason, Some(CloseReason::ConnectionLost));
}

/// A transfer may take its time in a debug build.
const LONG: Duration = Duration::from_secs(120);
const MIB: usize = 1024 * 1024;

/// A folder of its own in the home folder of the shared server.
async fn scratch(client: &SftpClient, what: &str) -> RemotePath {
    let home = client.home().await.unwrap();
    let unique = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
    let name = format!("{what}-{unique}");
    client.create_folder(&home, &name).await.unwrap();
    home.join(name.as_bytes()).unwrap()
}

async fn remove(client: &SftpClient, path: &RemotePath) {
    let hooks = Hooks::new();
    let outcome = timeout(LONG, delete(client, std::slice::from_ref(path), &hooks))
        .await
        .expect("delete timed out");
    assert_eq!(outcome.ending, Ending::Done);
    assert_eq!(outcome.report.lines, Vec::<String>::new());
}

async fn names(client: &SftpClient, folder: &RemotePath) -> Vec<String> {
    let listing = timeout(WAIT, client.list(folder))
        .await
        .expect("list timed out")
        .unwrap();
    let mut names: Vec<String> = listing
        .entries
        .iter()
        .map(|e| String::from_utf8_lossy(&e.name).into_owned())
        .collect();
    names.sort();
    names
}

fn random(len: usize) -> Vec<u8> {
    let mut bytes = vec![0; len];
    getrandom::fill(&mut bytes).unwrap();
    bytes
}

/// Everything below `folder`: a file with its bytes, a folder with `None`.
fn tree(folder: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    fn add(root: &Path, folder: &Path, found: &mut BTreeMap<PathBuf, Option<Vec<u8>>>) {
        for entry in fs::read_dir(folder).unwrap() {
            let at = entry.unwrap().path();
            let name = at.strip_prefix(root).unwrap().to_path_buf();
            if at.is_dir() {
                found.insert(name, None);
                add(root, &at, found);
            } else {
                found.insert(name, Some(fs::read(&at).unwrap()));
            }
        }
    }
    let mut found = BTreeMap::new();
    add(folder, folder, &mut found);
    found
}

/// `hooks` that run `act` at the first progress report that carries bytes of a file.
fn at_first_bytes(hooks: Hooks, act: impl FnOnce() + Send + 'static) -> Hooks {
    let act = Mutex::new(Some(act));
    hooks.on_progress(move |now| {
        if now.bytes_done > 0
            && let Some(act) = act.lock().unwrap().take()
        {
            act();
        }
    })
}

/// Hooks that cancel their job at its first bytes.
fn cancelling() -> Hooks {
    let cancel = Arc::new(OnceLock::<Cancel>::new());
    let at = cancel.clone();
    let hooks = at_first_bytes(Hooks::new(), move || at.get().unwrap().cancel());
    cancel.set(hooks.cancel().clone()).unwrap();
    hooks
}

#[tokio::test]
async fn a_file_and_a_folder_round_trip_byte_for_byte() {
    let Some(server) = support::server() else {
        return;
    };
    let (_session, rx, client) = open(&server, &server.host, server.port).await;
    drain(rx);
    let base = scratch(&client, "round").await;
    let from = tempfile::tempdir().unwrap();
    let odd = "a name with ' and # and é";
    fs::create_dir_all(from.path().join("tree/sub folder/hollow")).unwrap();
    fs::write(from.path().join("tree/random.bin"), random(8 * MIB)).unwrap();
    fs::write(from.path().join("tree/sub folder").join(odd), b"odd\n").unwrap();
    fs::write(from.path().join("tree/empty"), b"").unwrap();
    fs::write(from.path().join("single #'é"), random(100_000)).unwrap();
    let sources = [from.path().join("tree"), from.path().join("single #'é")];
    let hooks = Hooks::new();

    let up = timeout(LONG, upload(&client, &sources, &base, &hooks))
        .await
        .expect("upload timed out");

    assert_eq!(up.ending, Ending::Done);
    assert_eq!(up.report.lines, Vec::<String>::new());
    assert_eq!(names(&client, &base).await, ["single #'é", "tree"]);
    let to = tempfile::tempdir().unwrap();
    let remote = [
        base.join(b"tree").unwrap(),
        base.join("single #'é".as_bytes()).unwrap(),
    ];

    let down = timeout(LONG, download(&client, &remote, to.path(), &hooks))
        .await
        .expect("download timed out");

    assert_eq!(down.ending, Ending::Done);
    assert_eq!(down.report.lines, Vec::<String>::new());
    // Compared by name first, so that a failure does not print megabytes.
    let (sent, received) = (tree(from.path()), tree(to.path()));
    assert_eq!(
        sent.keys().collect::<Vec<_>>(),
        received.keys().collect::<Vec<_>>()
    );
    for (name, bytes) in &sent {
        assert!(received[name] == *bytes, "{} differs", name.display());
    }
    assert_eq!(hooks.questions(), []);
    remove(&client, &base).await;
}

#[tokio::test]
async fn replacing_keeps_the_mode() {
    let Some(server) = support::server() else {
        return;
    };
    let (session, rx, client) = open(&server, &server.host, server.port).await;
    drain(rx);
    let base = scratch(&client, "mode").await;
    let command = format!(
        "cd '{}' && echo old > secret && chmod 600 secret && echo old > target && \
         chmod 750 target && ln -s target link && echo old > locked && chmod 444 locked && \
         touch done\n",
        String::from_utf8(base.as_bytes().to_vec()).unwrap()
    );
    session.write(command.into_bytes()).await.unwrap();
    appears(&client, &base.join(b"done").unwrap()).await;
    let from = tempfile::tempdir().unwrap();
    fs::write(from.path().join("secret"), b"new secret").unwrap();
    fs::write(from.path().join("link"), b"new target").unwrap();
    // Its owner may not write it, nor the new file once it has its permissions.
    fs::write(from.path().join("locked"), b"new locked").unwrap();
    let sources = ["secret", "link", "locked"].map(|name| from.path().join(name));
    let hooks = Hooks::new().answers([Overwrite::Replace; 3]);

    let outcome = timeout(LONG, upload(&client, &sources, &base, &hooks))
        .await
        .expect("upload timed out");

    assert_eq!(outcome.ending, Ending::Done);
    // The one line names the file that was replaced through the link.
    let lines = &outcome.report.lines;
    assert_eq!(lines.len(), 1, "{lines:?}");
    let replaced = "/target\", which a link points to, was replaced.";
    assert!(lines[0].ends_with(replaced), "{lines:?}");
    assert_eq!(
        hooks.questions(),
        [
            ("secret".to_owned(), false),
            ("link".to_owned(), true),
            ("locked".to_owned(), false),
        ]
    );
    for (name, mode) in [("secret", 0o600), ("target", 0o750), ("locked", 0o444)] {
        let path = base.join(name.as_bytes()).unwrap();
        let stat = client.lstat(&path).await.unwrap().unwrap();
        assert_eq!(stat.kind, EntryKind::File, "{name}");
        assert_eq!(stat.permissions.unwrap() & 0o7777, mode, "{name}");
        assert_eq!(stat.size, Some(10), "{name}");
    }
    let link = base.join(b"link").unwrap();
    let stat = client.lstat(&link).await.unwrap().unwrap();
    assert_eq!(stat.kind, EntryKind::Link);
    assert_eq!(
        names(&client, &base).await,
        ["done", "link", "locked", "secret", "target"]
    );
    remove(&client, &base).await;
}

#[tokio::test]
async fn cancel_leaves_nothing_behind() {
    let Some(server) = support::server() else {
        return;
    };
    let (_session, rx, client) = open(&server, &server.host, server.port).await;
    drain(rx);
    let base = scratch(&client, "cancel").await;
    let from = tempfile::tempdir().unwrap();
    let file = from.path().join("large");
    fs::write(&file, random(32 * MIB)).unwrap();
    let sources = [file];

    let hooks = cancelling();
    let outcome = timeout(LONG, upload(&client, &sources, &base, &hooks))
        .await
        .expect("upload timed out");
    assert_eq!(outcome.ending, Ending::Cancelled);
    assert_eq!(outcome.report.lines, Vec::<String>::new());
    assert_eq!(names(&client, &base).await, Vec::<String>::new());

    // Whole this time, to have something to download.
    let whole = Hooks::new();
    let outcome = timeout(LONG, upload(&client, &sources, &base, &whole))
        .await
        .expect("upload timed out");
    assert_eq!(outcome.ending, Ending::Done);
    let to = tempfile::tempdir().unwrap();
    let remote = [base.join(b"large").unwrap()];
    let hooks = cancelling();

    let outcome = timeout(LONG, download(&client, &remote, to.path(), &hooks))
        .await
        .expect("download timed out");

    assert_eq!(outcome.ending, Ending::Cancelled);
    assert!(tree(to.path()).is_empty());
    assert_eq!(names(&client, &base).await, ["large"]);
    remove(&client, &base).await;
}

#[tokio::test]
async fn a_dropped_connection_ends_the_transfer() {
    let Some(server) = support::server() else {
        return;
    };
    let (_direct, rx, direct) = open(&server, &server.host, server.port).await;
    drain(rx);
    let base = scratch(&direct, "dropped").await;
    let from = tempfile::tempdir().unwrap();
    let file = from.path().join("large");
    fs::write(&file, random(32 * MIB)).unwrap();
    let sources = [file];

    // An upload: the temporary file stays on the server and is named.
    let (port, cut) = proxy(server.addr.clone()).await;
    let (_session, rx, client) = open(&server, "127.0.0.1", port).await;
    drain(rx);
    let hooks = at_first_bytes(Hooks::new(), move || cut.abort());
    let outcome = timeout(WAIT, upload(&client, &sources, &base, &hooks))
        .await
        .expect("the upload did not end");
    let Ending::Failed(error) = outcome.ending else {
        panic!("{:?}", outcome.ending);
    };
    assert!(error.is_lost(), "{error:?}");
    let left = names(&direct, &base).await;
    assert_eq!(left.len(), 1, "{left:?}");
    assert!(left[0].ends_with(".fernjo-part"), "{left:?}");
    let lines = &outcome.report.lines;
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains(&left[0]), "{lines:?}");

    // A download: nothing stays here.
    let whole = Hooks::new();
    let outcome = timeout(LONG, upload(&direct, &sources, &base, &whole))
        .await
        .expect("upload timed out");
    assert_eq!(outcome.ending, Ending::Done);
    let (port, cut) = proxy(server.addr.clone()).await;
    let (_session, rx, client) = open(&server, "127.0.0.1", port).await;
    drain(rx);
    let to = tempfile::tempdir().unwrap();
    let hooks = at_first_bytes(Hooks::new(), move || cut.abort());
    let remote = [base.join(b"large").unwrap()];
    let outcome = timeout(WAIT, download(&client, &remote, to.path(), &hooks))
        .await
        .expect("the download did not end");
    let Ending::Failed(error) = outcome.ending else {
        panic!("{:?}", outcome.ending);
    };
    assert!(error.is_lost(), "{error:?}");
    assert!(tree(to.path()).is_empty());
    remove(&direct, &base).await;
}

#[tokio::test]
async fn the_terminal_answers_during_a_transfer() {
    let Some(server) = support::server() else {
        return;
    };
    let (session, mut rx, client) = open(&server, &server.host, server.port).await;
    let (answered, answer) = oneshot::channel();
    // Takes the output for the whole test and looks for the answer in it.
    let events = tokio::spawn(async move {
        let mut answered = Some(answered);
        let mut output = Vec::new();
        while let Some(event) = rx.recv().await {
            if let SessionEvent::Output(bytes) = event
                && answered.is_some()
            {
                output.extend_from_slice(&bytes);
                if output.windows(9).any(|w| w == b"fernjo-42") {
                    let _ = answered.take().map(|answered| answered.send(()));
                }
            }
        }
    });
    let base = scratch(&client, "terminal").await;
    let from = tempfile::tempdir().unwrap();
    let file = from.path().join("large");
    fs::write(&file, vec![7; 64 * MIB]).unwrap();
    let sources = [file];
    let (started, start) = oneshot::channel();
    let hooks = at_first_bytes(Hooks::new(), move || {
        let _ = started.send(());
    });
    let mut job = std::pin::pin!(timeout(LONG, upload(&client, &sources, &base, &hooks)));
    tokio::select! {
        biased;
        started = start => started.unwrap(),
        _ = &mut job => panic!("the upload ended before it began"),
    }

    // The shell works out the number, so the echo of the command does not match.
    session
        .write(b"echo fernjo-$((40+2))\n".to_vec())
        .await
        .unwrap();
    tokio::select! {
        biased;
        answered = timeout(WAIT, answer) => answered.expect("no answer").unwrap(),
        _ = &mut job => panic!("the upload ended before the terminal answered"),
    }

    let outcome = job.await.expect("upload timed out");
    assert_eq!(outcome.ending, Ending::Done);
    remove(&client, &base).await;
    events.abort();
}
