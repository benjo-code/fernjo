//! The SFTP client and its listing limits against the in-process fake server (runs everywhere,
//! CI included).

mod sftp_support;

use std::time::Duration;

use fernjo_ssh::sftp::{EntryKind, Listing, RemotePath, SftpClient, SftpError, SftpOptions};
use sftp_support::{Behaviour, Fake, HOME, MTIME, Op, start};
use tokio::io::AsyncWriteExt;
use tokio::time::{sleep, timeout};

const WAIT: Duration = Duration::from_secs(10);

fn short() -> SftpOptions {
    SftpOptions {
        request_timeout: Duration::from_secs(1),
        listing_timeout: Duration::from_secs(1),
        ..SftpOptions::default()
    }
}

/// For listings that move a lot of data: only a request that stops is timed.
fn patient() -> SftpOptions {
    SftpOptions {
        listing_timeout: Duration::from_secs(60),
        ..SftpOptions::default()
    }
}

fn path(text: &str) -> RemotePath {
    RemotePath::new(text.as_bytes().to_vec()).unwrap()
}

async fn list(client: &SftpClient, folder: &str) -> Result<Listing, SftpError> {
    timeout(WAIT, client.list(&path(folder)))
        .await
        .expect("the listing ends")
}

async fn closed(client: &SftpClient) {
    timeout(WAIT, client.closed())
        .await
        .expect("the client's stream goes away");
}

async fn until(what: &str, condition: impl Fn() -> bool) {
    timeout(WAIT, async {
        while !condition() {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting until {what}"));
}

fn files(count: usize) -> Behaviour {
    Behaviour::Entries(
        (0..count)
            .map(|n| (format!("f{n}").into_bytes(), 0o100644))
            .collect(),
    )
}

#[tokio::test]
async fn lists_kinds_sizes_and_times() {
    let fake = Fake::new()
        .dir("/d/sub")
        .file("/d/a.txt", b"hello".to_vec())
        .mtime("/d/a.txt", 42)
        .link("/d/link", "a.txt")
        .special("/d/socket");
    let (client, control) = start(fake, short()).await;

    let listing = list(&client, "/d").await.unwrap();

    assert_eq!(listing.path, path("/d"));
    assert!(!listing.truncated);
    assert_eq!(listing.left_out, 0);
    let seen: Vec<_> = listing
        .entries
        .iter()
        .map(|e| (e.name.as_slice(), e.kind, e.size, e.mtime))
        .collect();
    assert_eq!(
        seen,
        [
            (&b"a.txt"[..], EntryKind::File, Some(5), Some(42)),
            (&b"link"[..], EntryKind::Link, Some(5), Some(MTIME)),
            (&b"socket"[..], EntryKind::Other, Some(0), Some(MTIME)),
            (&b"sub"[..], EntryKind::Folder, Some(0), Some(MTIME)),
        ]
    );
    until("the handle is closed", || control.open_handles() == 0).await;
}

#[tokio::test]
async fn entries_without_a_file_type_are_other() {
    let entries = vec![(b"none".to_vec(), 0), (b"bits".to_vec(), 0o644)];
    let (client, _control) =
        start(Fake::new().behaviour(Behaviour::Entries(entries)), short()).await;

    let listing = list(&client, HOME).await.unwrap();

    let kinds: Vec<_> = listing.entries.iter().map(|e| e.kind).collect();
    assert_eq!(kinds, [EntryKind::Other, EntryKind::Other]);
    assert_eq!(listing.entries[0].size, None);
    assert_eq!(listing.entries[0].mtime, None);
}

#[tokio::test]
async fn a_listing_stops_at_10_000_entries() {
    let fake = Fake::new().behaviour(Behaviour::EndlessListing);
    let (client, control) = start(fake, patient()).await;

    let listing = list(&client, HOME).await.unwrap();

    assert_eq!(listing.entries.len(), 10_000);
    assert!(listing.truncated);
    assert_eq!(listing.entries[9_999].name, b"f9999");
    until("the handle is closed", || control.open_handles() == 0).await;
}

#[tokio::test]
async fn exactly_10_000_entries_are_not_truncated() {
    let (client, _control) = start(Fake::new().behaviour(files(10_000)), patient()).await;

    let listing = list(&client, HOME).await.unwrap();

    assert_eq!(listing.entries.len(), 10_000);
    assert!(!listing.truncated);
}

#[tokio::test]
async fn names_over_4_mib_truncate_the_listing() {
    let entries = (0..5_000)
        .map(|n| (format!("{n:0>1024}").into_bytes(), 0o100644))
        .collect();
    let fake = Fake::new().behaviour(Behaviour::Entries(entries));
    let (client, _control) = start(fake, patient()).await;

    let listing = list(&client, HOME).await.unwrap();

    assert!(listing.truncated);
    let bytes: usize = listing.entries.iter().map(|e| e.name.len()).sum();
    assert_eq!(bytes, 4 * 1024 * 1024);
    assert_eq!(listing.entries.len(), 4_096);
}

#[tokio::test]
async fn unusable_names_are_left_out_and_counted() {
    let names: [Vec<u8>; 7] = [
        b".".to_vec(),
        b"..".to_vec(),
        vec![b'x'; 1025],
        b"a/b".to_vec(),
        b"a\0b".to_vec(),
        vec![b'y'; 1024],
        b"...".to_vec(),
    ];
    let entries = names.into_iter().map(|n| (n, 0o100644)).collect();
    let fake = Fake::new().behaviour(Behaviour::Entries(entries));
    let (client, _control) = start(fake, short()).await;

    let listing = list(&client, HOME).await.unwrap();

    assert_eq!(listing.left_out, 3);
    assert!(!listing.truncated);
    let kept: Vec<_> = listing.entries.iter().map(|e| e.name.clone()).collect();
    assert_eq!(kept, [vec![b'y'; 1024], b"...".to_vec()]);
}

#[tokio::test]
async fn non_utf8_names_are_kept() {
    let fake = Fake::new().file(b"/d/\xff\xfe", Vec::new());
    let (client, _control) = start(fake, short()).await;

    let listing = list(&client, "/d").await.unwrap();

    assert_eq!(listing.entries.len(), 1);
    assert_eq!(listing.entries[0].name, b"\xff\xfe");
    // The same bytes address the entry again.
    let again = listing.path.join(&listing.entries[0].name).unwrap();
    assert!(client.stat(&again).await.unwrap().is_some());
}

#[tokio::test]
async fn a_hundred_empty_replies_end_the_read() {
    let fake = Fake::new().behaviour(Behaviour::EmptyReplies);
    let (client, control) = start(fake, patient()).await;

    let error = list(&client, HOME).await.unwrap_err();

    assert_eq!(error.code(), "listing_failed");
    assert_eq!(control.readdirs(), 100);
    assert!(!client.is_lost());
    until("the handle is closed", || control.open_handles() == 0).await;
}

#[tokio::test]
async fn only_empty_replies_in_a_row_count() {
    let fake = Fake::new().behaviour(Behaviour::GappedListing {
        empty: 99,
        rounds: 3,
    });
    let (client, _control) = start(fake, patient()).await;

    let listing = list(&client, HOME).await.unwrap();

    assert_eq!(listing.entries.len(), 3);
}

#[tokio::test]
async fn a_slow_listing_hits_the_deadline() {
    // Every reply is in time for the request timeout; the whole read is not.
    let fake = Fake::new()
        .behaviour(files(20))
        .behaviour(Behaviour::SlowListing(Duration::from_millis(200)));
    let (client, control) = start(fake, short()).await;

    let error = list(&client, HOME).await.unwrap_err();

    assert_eq!(error.code(), "listing_failed");
    assert!(!client.is_lost());
    until("the handle is closed", || control.open_handles() == 0).await;
}

#[tokio::test]
async fn a_stalled_reply_loses_the_channel() {
    let fake = Fake::new().behaviour(Behaviour::Stall(Op::Stat));
    let (client, _control) = start(fake, short()).await;

    let error = timeout(WAIT, client.stat(&path(HOME)))
        .await
        .expect("the request times out")
        .unwrap_err();

    assert_eq!(error.code(), "sftp_timeout");
    assert!(error.is_lost());
    assert!(client.is_lost());
    assert_eq!(
        client.home().await.unwrap_err().code(),
        "sftp_lost",
        "later calls do not reach the server"
    );
    closed(&client).await;
}

#[tokio::test]
async fn an_oversize_packet_loses_the_channel() {
    let fake = Fake::new().behaviour(Behaviour::OversizePacket);
    let (client, _control) = start(fake, patient()).await;

    let error = list(&client, HOME).await.unwrap_err();

    assert_eq!(error.code(), "sftp_lost");
    assert!(client.is_lost());
    closed(&client).await;
}

#[tokio::test]
async fn a_cut_connection_loses_the_client() {
    let (client, control) = start(Fake::new(), short()).await;

    control.cut();

    closed(&client).await;
    assert!(client.is_lost());
    assert_eq!(client.home().await.unwrap_err(), SftpError::Lost);
}

#[tokio::test]
async fn close_ends_the_client_and_its_stream() {
    let (client, _control) = start(Fake::new(), short()).await;
    assert!(!client.is_lost());

    client.clone().close();

    assert!(client.is_lost());
    closed(&client).await;
    assert_eq!(client.home().await.unwrap_err(), SftpError::Lost);
}

#[tokio::test]
async fn close_fails_a_waiting_request() {
    let fake = Fake::new().behaviour(Behaviour::Stall(Op::Stat));
    // The default request timeout is far above the test's patience.
    let (client, _control) = start(fake, SftpOptions::default()).await;
    let waiting = tokio::spawn({
        let client = client.clone();
        async move { client.stat(&path(HOME)).await }
    });
    sleep(Duration::from_millis(50)).await;

    client.close();

    let reply = timeout(WAIT, waiting)
        .await
        .expect("the request ends")
        .unwrap();
    assert_eq!(reply, Err(SftpError::Lost));
    closed(&client).await;
}

/// A peer that accepts a few bytes and then nothing: the write of the first packet never ends, so
/// only cutting the stream gets the client's tasks to let go of it.
#[tokio::test]
async fn a_peer_that_reads_nothing_cannot_keep_the_stream() {
    let (near, mut far) = tokio::io::duplex(4);

    let error = timeout(WAIT, SftpClient::start(near, short()))
        .await
        .expect("start ends")
        .map(|_| ())
        .unwrap_err();

    assert_eq!(error, SftpError::TimedOut);
    // Writing fails once the other end of the pipe is dropped; nothing was ever read.
    timeout(WAIT, async { while far.write_all(b"x").await.is_ok() {} })
        .await
        .expect("the client's end of the stream is dropped");
}

#[tokio::test]
async fn an_abandoned_start_frees_the_stream() {
    let (near, mut far) = tokio::io::duplex(4);

    let abandoned = timeout(
        Duration::from_millis(100),
        SftpClient::start(near, SftpOptions::default()),
    )
    .await;

    assert!(abandoned.is_err());
    timeout(WAIT, async { while far.write_all(b"x").await.is_ok() {} })
        .await
        .expect("the client's end of the stream is dropped");
}

#[tokio::test]
async fn dropping_a_listing_closes_its_handle() {
    let fake = Fake::new()
        .behaviour(files(1_000))
        .behaviour(Behaviour::SlowListing(Duration::from_millis(20)));
    let (client, control) = start(fake, patient()).await;
    let reading = tokio::spawn({
        let client = client.clone();
        async move { client.list(&path(HOME)).await }
    });
    until("entries are being read", || control.readdirs() > 0).await;
    assert_eq!(control.open_handles(), 1);

    reading.abort();

    until("the handle is closed", || control.open_handles() == 0).await;
    assert!(!client.is_lost());
}

#[tokio::test]
async fn dropping_a_listing_while_the_folder_opens_closes_its_handle() {
    let fake = Fake::new().behaviour(Behaviour::SlowOpen(Duration::from_millis(500)));
    let (client, control) = start(fake, patient()).await;

    let abandoned = timeout(Duration::from_millis(50), client.list(&path(HOME))).await;

    assert!(abandoned.is_err());
    assert_eq!(control.opened(), 0, "dropped before the handle arrived");
    until("the handle is opened and closed", || {
        control.opened() == 1 && control.open_handles() == 0
    })
    .await;
    assert_eq!(control.readdirs(), 0);
}

#[tokio::test]
async fn an_unreadable_folder_is_permission_denied() {
    let fake = Fake::new().dir("/secret").mode("/secret", 0);
    let (client, _control) = start(fake, short()).await;

    let error = list(&client, "/secret").await.unwrap_err();

    assert_eq!(error.code(), "remote_permission_denied");
    assert!(!client.is_lost());
    assert!(list(&client, HOME).await.is_ok());
}

#[tokio::test]
async fn a_missing_folder_is_not_found() {
    let (client, _control) = start(Fake::new(), short()).await;

    let error = list(&client, "/nowhere").await.unwrap_err();

    assert_eq!(error.code(), "remote_not_found");
    assert!(!client.is_lost());
}

#[tokio::test]
async fn stat_follows_links_and_lstat_does_not() {
    let fake = Fake::new()
        .file("/d/a", b"abc".to_vec())
        .mode("/d/a", 0o600)
        .link("/d/l", "a")
        .link("/d/dangling", "gone");
    let (client, _control) = start(fake, short()).await;

    let followed = client.stat(&path("/d/l")).await.unwrap().unwrap();
    assert_eq!(followed.kind, EntryKind::File);
    assert_eq!(followed.size, Some(3));
    assert_eq!(followed.permissions, Some(0o100600));
    assert_eq!(followed.mtime, Some(MTIME));
    let link = client.lstat(&path("/d/l")).await.unwrap().unwrap();
    assert_eq!(link.kind, EntryKind::Link);
    assert!(client.stat(&path("/d/dangling")).await.unwrap().is_none());
    assert!(client.lstat(&path("/d/dangling")).await.unwrap().is_some());
    assert!(client.lstat(&path("/d/none")).await.unwrap().is_none());
}

#[tokio::test]
async fn home_and_typed_paths_are_resolved_by_the_server() {
    let fake = Fake::new()
        .dir("/home/user/docs")
        .link("/home/user/www", "/var/www")
        .dir("/var/www");
    let (client, _control) = start(fake, short()).await;
    let home = client.home().await.unwrap();
    assert_eq!(home, path(HOME));

    for (current, typed, expected) in [
        (HOME, "docs", "/home/user/docs"),
        (HOME, "..", "/home"),
        ("/home", "user/./docs/", "/home/user/docs"),
        (HOME, "/var//www", "/var/www"),
        (HOME, "www", "/var/www"),
        ("/", "var", "/var"),
    ] {
        let resolved = client.resolve_typed(&path(current), typed).await;
        assert_eq!(resolved, Ok(path(expected)), "{current} + {typed}");
    }
    assert_eq!(
        client.resolve_typed(&home, "nowhere").await,
        Err(SftpError::NotFound)
    );
}

#[tokio::test]
async fn unusable_typed_paths_are_refused() {
    let (client, _control) = start(Fake::new(), short()).await;
    let home = path(HOME);
    let long = format!("/{}", "a".repeat(4096));

    for typed in ["", "a\0b", long.as_str()] {
        assert_eq!(
            client.resolve_typed(&home, typed).await,
            Err(SftpError::InvalidPath)
        );
    }
}

#[tokio::test]
async fn a_server_path_that_is_not_usable_is_invalid() {
    let too_long = format!("/{}", "a".repeat(4096)).into_bytes();
    for answer in [b"relative".to_vec(), b"/a\0b".to_vec(), too_long] {
        let fake = Fake::new().behaviour(Behaviour::Realpath(answer));
        let (client, _control) = start(fake, short()).await;

        assert_eq!(client.home().await, Err(SftpError::InvalidPath));
        assert!(!client.is_lost());
    }
}

#[tokio::test]
async fn listing_something_that_is_not_a_folder_says_so() {
    let fake = Fake::new()
        .file("/d/a", b"abc".to_vec())
        .special("/d/socket")
        .link("/d/to-file", "a");
    let (client, _control) = start(fake, short()).await;

    for typed in ["/d/a", "/d/socket", "/d/to-file"] {
        let error = list(&client, typed).await.unwrap_err();
        assert_eq!(error.code(), "remote_not_a_folder", "{typed}");
    }
    assert!(!client.is_lost());
}

/// A server that falls silent while a listing runs. The listing's deadline and the request's timeout
/// are both one second and both can expire in the same timer tick: a silent `opendir` gives
/// `listing_failed`, a silent `readdir` mostly `sftp_timeout` (the request is polled first) and
/// sometimes `listing_failed`. The channel is gone at the latest one timeout later in all cases.
async fn a_silent_server_ends_the_listing_and_the_client(stalled: Op) {
    let fake = Fake::new().behaviour(Behaviour::Stall(stalled));
    let (client, _control) = start(fake, short()).await;

    let error = list(&client, HOME).await.unwrap_err();

    assert!(
        matches!(error, SftpError::ListingFailed | SftpError::TimedOut),
        "{error:?}"
    );
    closed(&client).await;
    assert!(client.is_lost());
}

#[tokio::test]
async fn a_stalled_opendir_ends_the_listing_and_the_client() {
    a_silent_server_ends_the_listing_and_the_client(Op::Opendir).await;
}

#[tokio::test]
async fn a_stalled_readdir_ends_the_listing_and_the_client() {
    a_silent_server_ends_the_listing_and_the_client(Op::Readdir).await;
}
