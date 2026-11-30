//! New folder, rename and delete against the in-process fake server (runs everywhere, CI
//! included). The server is untrusted: delete must stay inside what was selected.

mod sftp_support;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use fernjo_ssh::sftp::{
    Ending, JobHooks, JobLimits, Outcome, RemotePath, SftpClient, SftpError, SftpOptions, delete,
};
use sftp_support::{Behaviour, Control, Fake, Hooks, Op, start};
use tokio::time::{sleep, timeout};

const WAIT: Duration = Duration::from_secs(10);

fn path(text: &str) -> RemotePath {
    RemotePath::new(text.as_bytes().to_vec()).unwrap()
}

fn short() -> SftpOptions {
    SftpOptions {
        request_timeout: Duration::from_secs(1),
        ..SftpOptions::default()
    }
}

fn limited(limits: JobLimits) -> SftpOptions {
    SftpOptions {
        limits,
        ..SftpOptions::default()
    }
}

async fn run(client: &SftpClient, targets: &[&str], hooks: &Hooks) -> Outcome {
    let targets: Vec<_> = targets.iter().map(|t| path(t)).collect();
    timeout(WAIT, delete(client, &targets, hooks))
        .await
        .expect("the job ends")
}

fn done_without_report(outcome: &Outcome) {
    assert_eq!(outcome.ending, Ending::Done);
    assert_eq!(outcome.report.lines, Vec::<String>::new());
    assert_eq!(outcome.report.more, 0);
}

/// 5 items, 4 levels and 15 bytes of names below `/d/tree`.
fn tree() -> Fake {
    Fake::new()
        .file("/d/tree/a", b"1".to_vec())
        .file("/d/tree/sub/deeper/b", b"2".to_vec())
}

/// A folder to delete with links in and next to it, and what the links point to.
fn linked() -> Fake {
    Fake::new()
        .file("/keep/file", b"kept".to_vec())
        .file("/keep/folder/c", b"kept too".to_vec())
        .file("/d/tree/a", b"1".to_vec())
        .file("/d/tree/sub/deeper/b", b"2".to_vec())
        .link("/d/tree/file-link", "/keep/file")
        .link("/d/tree/sub/folder-link", "/keep/folder")
        .link("/d/top-link", "/keep/folder")
}

fn assert_kept(control: &Control) {
    assert_eq!(control.read("/keep/file"), Some(b"kept".to_vec()));
    assert_eq!(control.read("/keep/folder/c"), Some(b"kept too".to_vec()));
}

#[tokio::test]
async fn new_folder_and_rename_refuse_existing_names() {
    let fake = Fake::new()
        .file("/d/a", b"abc".to_vec())
        .dir("/d/sub")
        .link("/d/dangling", "gone");
    let (client, control) = start(fake, short()).await;
    let folder = path("/d");
    let a = path("/d/a");
    let before = control.paths();

    for taken in ["a", "sub", "dangling"] {
        let created = client.create_folder(&folder, taken).await;
        assert_eq!(created, Err(SftpError::NameExists), "{taken}");
        let renamed = client.rename(&a, taken).await;
        assert_eq!(renamed, Err(SftpError::NameExists), "{taken}");
    }
    for unusable in ["", ".", "..", "x/y", "x\0"] {
        let created = client.create_folder(&folder, unusable).await;
        assert_eq!(created, Err(SftpError::InvalidName), "{unusable:?}");
        let renamed = client.rename(&a, unusable).await;
        assert_eq!(renamed, Err(SftpError::InvalidName), "{unusable:?}");
    }
    assert_eq!(
        client.rename(&path("/"), "x").await,
        Err(SftpError::InvalidPath)
    );
    assert_eq!(control.paths(), before);
    assert_eq!(control.changes(), Vec::<String>::new());

    client.create_folder(&folder, "new é").await.unwrap();
    assert!(control.exists("/d/new é"));
    client.rename(&a, "b").await.unwrap();
    assert!(!control.exists("/d/a"));
    assert_eq!(control.read("/d/b"), Some(b"abc".to_vec()));
    client.rename(&path("/d/sub"), "moved").await.unwrap();
    assert!(control.exists("/d/moved"));
    assert_eq!(
        client.rename(&a, "c").await,
        Err(SftpError::NotFound),
        "what is not there cannot be renamed"
    );
}

#[tokio::test]
async fn a_refused_new_folder_or_rename_says_why() {
    let fake = Fake::new()
        .file("/d/a", b"abc".to_vec())
        .behaviour(Behaviour::Refuse(b"/d/new".to_vec()))
        .behaviour(Behaviour::Refuse(b"/d/a".to_vec()));
    let (client, _control) = start(fake, short()).await;

    assert_eq!(
        client.create_folder(&path("/d"), "new").await,
        Err(SftpError::PermissionDenied)
    );
    assert_eq!(
        client.rename(&path("/d/a"), "b").await,
        Err(SftpError::PermissionDenied)
    );
}

#[tokio::test]
async fn delete_removes_inside_out_and_never_follows_a_link() {
    let (client, control) = start(linked(), short()).await;
    let hooks = Arc::new(Hooks::new());

    // Spawned: a job's future has to be `Send`.
    let job = tokio::spawn({
        let client = client.clone();
        let hooks = hooks.clone();
        async move {
            let targets = [path("/d/tree"), path("/d/top-link")];
            delete(&client, &targets, &*hooks).await
        }
    });
    let outcome = timeout(WAIT, job).await.expect("the job ends").unwrap();

    done_without_report(&outcome);
    assert!(!control.exists("/d/tree"));
    assert!(!control.exists("/d/top-link"));
    assert_kept(&control);
    // The fake refuses to remove a folder that is not empty; the order shows it too.
    let changes = control.changes();
    assert_eq!(changes.len(), 8, "{changes:?}");
    let at = |change: &str| changes.iter().position(|c| c == change).expect(change);
    assert!(at("remove /d/tree/sub/deeper/b") < at("rmdir /d/tree/sub/deeper"));
    assert!(at("rmdir /d/tree/sub/deeper") < at("rmdir /d/tree/sub"));
    assert!(at("remove /d/tree/sub/folder-link") < at("rmdir /d/tree/sub"));
    assert!(at("rmdir /d/tree/sub") < at("rmdir /d/tree"));
    assert!(changes.contains(&"remove /d/top-link".to_owned()));

    let last = hooks.progressed().pop().expect("progress was reported");
    assert_eq!((last.files_done, last.files_total), (8, 8));
    assert_eq!((last.bytes_done, last.bytes_total), (0, 0));
    assert!(
        hooks
            .progressed()
            .iter()
            .any(|p| p.current == "folder-link")
    );
    assert_eq!(control.open_handles(), 0);
}

#[tokio::test]
async fn a_listing_that_follows_links_does_not_make_delete_follow_them() {
    let fake = linked().behaviour(Behaviour::FollowingListing);
    let (client, control) = start(fake, short()).await;

    let outcome = run(&client, &["/d/tree"], &Hooks::new()).await;

    done_without_report(&outcome);
    assert!(!control.exists("/d/tree"));
    assert_kept(&control);
}

/// A job that has `swap` done to the server by another program, as soon as the delete (not the
/// walk before it) reaches the entry `name`.
async fn delete_while_swapping(
    fake: Fake,
    name: &'static str,
    swap: impl Fn(&Control) + Send + Sync + 'static,
) -> (Outcome, Arc<Control>) {
    let (client, control) = start(fake, short()).await;
    let control = Arc::new(control);
    let other = control.clone();
    let done = AtomicBool::new(false);
    let hooks = Hooks::new().on_progress(move |now| {
        if now.files_total > 0 && now.current == name && !done.swap(true, Ordering::SeqCst) {
            swap(&other);
        }
    });
    let outcome = run(&client, &["/d/tree"], &hooks).await;
    (outcome, control)
}

fn assert_says_swapped(outcome: &Outcome) {
    let lines = &outcome.report.lines;
    assert!(
        lines.iter().any(|line| line.contains("took the place")),
        "{lines:?}"
    );
}

#[tokio::test]
async fn a_folder_swapped_for_a_link_after_the_walk_is_not_deleted_through() {
    // the folder of the entry itself, and one further up
    for (swapped, target) in [("/d/tree/sub/deeper", "/keep"), ("/d/tree/sub", "/keep/up")] {
        let fake = Fake::new()
            .file("/keep/x", b"kept".to_vec())
            .file("/keep/up/deeper/x", b"kept".to_vec())
            .file("/d/tree/sub/deeper/x", b"1".to_vec());
        let (outcome, control) = delete_while_swapping(fake, "x", move |control| {
            control.put_link(swapped, target);
        })
        .await;

        assert_eq!(outcome.ending, Ending::Done);
        assert!(control.exists("/keep/x"), "{swapped}");
        assert!(control.exists("/keep/up/deeper/x"), "{swapped}");
        assert_says_swapped(&outcome);
        // nothing that holds what was left is removed
        assert!(control.exists("/d/tree"), "{swapped}");
    }
}

#[tokio::test]
async fn a_folder_swapped_while_its_entries_go_costs_at_most_one_of_the_target() {
    let names = ["a", "b", "c", "d", "e"];
    let mut fake = Fake::new();
    for name in names {
        fake = fake
            .file(format!("/keep/{name}"), b"kept".to_vec())
            .file(format!("/d/tree/sub/{name}"), b"1".to_vec());
    }
    // removals go from the last name to the first: this is the second one
    let (outcome, control) = delete_while_swapping(fake, "d", |control| {
        control.put_link("/d/tree/sub", "/keep");
    })
    .await;

    assert_eq!(outcome.ending, Ending::Done);
    let kept = names
        .iter()
        .filter(|name| control.exists(format!("/keep/{name}")))
        .count();
    assert!(kept >= names.len() - 1, "{kept} of {} kept", names.len());
    assert_says_swapped(&outcome);
}

/// `/d/tree/sub` with the files `names`, and a folder `/keep` with files of the same names.
fn twins(names: &[&str]) -> Fake {
    names.iter().fold(Fake::new(), |fake, name| {
        fake.file(format!("/keep/{name}"), b"kept".to_vec())
            .file(format!("/d/tree/sub/{name}"), b"1".to_vec())
    })
}

fn kept(control: &Control, names: &[&str]) -> usize {
    names
        .iter()
        .filter(|name| control.exists(format!("/keep/{name}")))
        .count()
}

fn link_on(on: Op, path: &str) -> Behaviour {
    Behaviour::LinkOn {
        on,
        path: path.into(),
        at: "/d/tree/sub".into(),
        to: "/keep".into(),
    }
}

/// What the folder's path resolves to now says nothing: it is compared with where the walked
/// folder has to be.
#[tokio::test]
async fn a_swap_just_before_the_folder_is_resolved_is_noticed() {
    let names = ["a", "b", "c"];
    let fake = twins(&names).behaviour(link_on(Op::Realpath, "/d/tree/sub"));
    let (client, control) = start(fake, short()).await;

    let outcome = run(&client, &["/d/tree"], &Hooks::new()).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert_eq!(kept(&control, &names), names.len());
    assert_says_swapped(&outcome);
}

#[tokio::test]
async fn a_folder_is_asked_about_after_each_removal_is_there() {
    let names = ["a", "b", "c", "d", "e"];
    // the swap arrives with the removal of "d", ahead of it
    let fake = twins(&names).behaviour(link_on(Op::Remove, "/d/tree/sub/d"));
    let (client, control) = start(fake, short()).await;

    let outcome = run(&client, &["/d/tree"], &Hooks::new()).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert_eq!(kept(&control, &names), names.len() - 1);
}

#[tokio::test]
async fn a_removal_that_may_have_gone_elsewhere_is_told() {
    // the only entry: no later removal would notice
    let fake = twins(&["only"]).behaviour(link_on(Op::Remove, "/d/tree/sub/only"));
    let (client, control) = start(fake, short()).await;

    let outcome = run(&client, &["/d/tree"], &Hooks::new()).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert!(!control.exists("/keep/only"));
    let lines = &outcome.report.lines;
    assert!(
        lines
            .iter()
            .any(|line| line.contains("/d/tree/sub:") && line.contains("may have")),
        "{lines:?}"
    );
}

#[tokio::test]
async fn a_swapped_folder_is_told_once() {
    let names = ["a", "b", "c", "d", "e"];
    let (outcome, control) = delete_while_swapping(twins(&names), "e", |control| {
        control.put_link("/d/tree/sub", "/keep");
    })
    .await;

    assert_eq!(kept(&control, &names), names.len());
    let swapped = outcome
        .report
        .lines
        .iter()
        .filter(|line| line.contains("took the place"))
        .count();
    assert_eq!(swapped, 1, "{:?}", outcome.report.lines);
}

/// A server whose `realpath` does not follow a link at the end of a path still tells it by
/// `lstat`.
#[tokio::test]
async fn a_swap_is_noticed_without_a_resolving_realpath() {
    for swapped in ["/d/tree/sub/deeper", "/d/tree/sub"] {
        let fake = Fake::new()
            .file("/keep/x", b"kept".to_vec())
            .file("/keep/deeper/x", b"kept".to_vec())
            .file("/d/tree/sub/deeper/x", b"1".to_vec())
            .behaviour(Behaviour::RealpathKeepsLinks);
        let (outcome, control) = delete_while_swapping(fake, "x", move |control| {
            control.put_link(swapped, "/keep");
        })
        .await;

        assert!(control.exists("/keep/x"), "{swapped}");
        assert!(control.exists("/keep/deeper/x"), "{swapped}");
        assert_says_swapped(&outcome);
    }
}

#[tokio::test]
async fn what_another_program_removed_meanwhile_holds_nothing_back() {
    let fake = Fake::new()
        .file("/d/tree/sub/a", b"1".to_vec())
        .file("/d/tree/sub/b", b"2".to_vec());
    let (outcome, control) = delete_while_swapping(fake, "b", |control| {
        for path in ["/d/tree/sub/a", "/d/tree/sub/b", "/d/tree/sub"] {
            control.take(path);
        }
    })
    .await;

    assert_eq!(outcome.ending, Ending::Done);
    assert!(!control.exists("/d/tree"));
    let lines = &outcome.report.lines;
    assert!(
        lines.iter().all(|line| line.contains("not there")),
        "{lines:?}"
    );
}

/// The way to the selected entry may lead through links; only what is below it was walked.
#[tokio::test]
async fn a_selection_reached_through_a_link_is_deleted() {
    let fake = Fake::new()
        .file("/d/tree/sub/a", b"1".to_vec())
        .link("/way", "/d");
    let (client, control) = start(fake, short()).await;

    let outcome = run(&client, &["/way/tree"], &Hooks::new()).await;

    done_without_report(&outcome);
    assert!(!control.exists("/d/tree"));
}

/// Only the resolved path shows a folder swapped further up once its removals have begun: every
/// folder on the way is still a folder.
#[tokio::test]
async fn a_folder_swapped_further_up_during_the_removals_costs_at_most_one() {
    let names = ["a", "b", "c", "d", "e"];
    let fake = names.iter().fold(Fake::new(), |fake, name| {
        fake.file(format!("/keep/deeper/{name}"), b"kept".to_vec())
            .file(format!("/d/tree/sub/deeper/{name}"), b"1".to_vec())
    });
    let fake = fake.behaviour(link_on(Op::Remove, "/d/tree/sub/deeper/d"));
    let (client, control) = start(fake, short()).await;

    let outcome = run(&client, &["/d/tree"], &Hooks::new()).await;

    assert_eq!(outcome.ending, Ending::Done);
    let kept = names
        .iter()
        .filter(|name| control.exists(format!("/keep/deeper/{name}")))
        .count();
    assert_eq!(kept, names.len() - 1);
}

/// Without any link followed by `realpath`, every level on the way is still asked for its type
/// before a folder's first removal.
#[tokio::test]
async fn every_level_is_looked_at_before_a_folder_is_emptied() {
    let fake = Fake::new()
        .file("/keep/deeper/x", b"kept".to_vec())
        .file("/d/tree/sub/deeper/x", b"1".to_vec())
        .behaviour(Behaviour::TextRealpath);
    let (outcome, control) = delete_while_swapping(fake, "x", |control| {
        control.put_link("/d/tree/sub", "/keep");
    })
    .await;

    assert!(control.exists("/keep/deeper/x"));
    assert_says_swapped(&outcome);
}

#[tokio::test]
async fn a_folder_that_cannot_be_checked_keeps_its_content() {
    let fake = Fake::new()
        .file("/d/tree/sub/a", b"1".to_vec())
        .file("/d/tree/sub/b", b"2".to_vec())
        .behaviour(Behaviour::RefuseRealpath(b"/d/tree/sub".to_vec()));
    let (client, control) = start(fake, short()).await;

    let outcome = run(&client, &["/d/tree"], &Hooks::new()).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert!(control.exists("/d/tree/sub/a") && control.exists("/d/tree/sub/b"));
    let lines = &outcome.report.lines;
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("could not be checked"), "{lines:?}");
}

/// A folder is left and entered again around each of its subfolders.
#[tokio::test]
async fn a_swapped_folder_with_subfolders_is_told_once() {
    let fake = ["a", "c", "e"]
        .iter()
        .fold(Fake::new().dir("/keep"), |fake, name| {
            fake.file(format!("/d/tree/sub/{name}"), b"1".to_vec())
        })
        .file("/d/tree/sub/b/x", b"1".to_vec())
        .file("/d/tree/sub/d/x", b"1".to_vec());
    let (outcome, _control) = delete_while_swapping(fake, "e", |control| {
        control.put_link("/d/tree/sub", "/keep");
    })
    .await;

    let lines = &outcome.report.lines;
    let own = lines
        .iter()
        .filter(|line| line.starts_with("/d/tree/sub: "))
        .count();
    assert_eq!(own, 1, "{lines:?}");
}

/// A path the server resolves to something longer than a path may be: that folder cannot be
/// checked, and the job goes on.
#[tokio::test]
async fn a_resolved_path_that_grows_too_long_fails_its_folder_only() {
    let mut long = b"/".to_vec();
    long.resize(4095, b'p');
    let fake = Fake::new()
        .file("/d/tree/a", b"1".to_vec())
        .file("/d/other", b"2".to_vec())
        .behaviour(Behaviour::Realpath(long));
    let (client, control) = start(fake, short()).await;

    let outcome = run(&client, &["/d/tree", "/d/other"], &Hooks::new()).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert!(control.exists("/d/tree/a"));
    assert!(!control.exists("/d/other"));
    let lines = &outcome.report.lines;
    assert!(lines[0].contains("could not be checked"), "{lines:?}");
}

#[tokio::test]
async fn a_job_above_a_limit_changes_nothing() {
    let exact = JobLimits {
        items: 5,
        depth: 4,
        name_bytes: 15,
    };
    let default = JobLimits::default();
    for limits in [
        JobLimits {
            items: 3,
            ..default
        },
        JobLimits {
            depth: 2,
            ..default
        },
        JobLimits {
            name_bytes: 10,
            ..default
        },
        JobLimits { items: 4, ..exact },
        JobLimits { depth: 3, ..exact },
        JobLimits {
            name_bytes: 14,
            ..exact
        },
    ] {
        let (client, control) = start(tree(), limited(limits)).await;
        let before = control.paths();

        let outcome = run(&client, &["/d/tree"], &Hooks::new()).await;

        assert_eq!(
            outcome.ending,
            Ending::Failed(SftpError::JobTooLarge),
            "{limits:?}"
        );
        assert_eq!(control.paths(), before);
        assert_eq!(control.changes(), Vec::<String>::new());
        assert!(!client.is_lost());
    }

    let (client, control) = start(tree(), limited(exact)).await;
    done_without_report(&run(&client, &["/d/tree"], &Hooks::new()).await);
    assert!(!control.exists("/d/tree"));
}

#[tokio::test]
async fn the_limits_count_over_all_selected_entries() {
    let fake = Fake::new()
        .file("/d/a", Vec::new())
        .file("/d/b", Vec::new());
    let limits = JobLimits {
        items: 1,
        ..JobLimits::default()
    };
    let (client, control) = start(fake, limited(limits)).await;

    let outcome = run(&client, &["/d/a", "/d/b"], &Hooks::new()).await;

    assert_eq!(outcome.ending, Ending::Failed(SftpError::JobTooLarge));
    assert_eq!(control.changes(), Vec::<String>::new());
}

#[tokio::test]
async fn an_endless_listing_makes_the_job_too_large() {
    let fake = Fake::new().dir("/d").behaviour(Behaviour::EndlessListing);
    let limits = JobLimits {
        items: 1_000,
        ..JobLimits::default()
    };
    let (client, control) = start(fake, limited(limits)).await;

    let outcome = run(&client, &["/d"], &Hooks::new()).await;

    assert_eq!(outcome.ending, Ending::Failed(SftpError::JobTooLarge));
    assert_eq!(control.changes(), Vec::<String>::new());
    assert!(control.readdirs() <= 11);
}

#[tokio::test]
async fn unusable_names_count_towards_the_limits() {
    let entries = (0..20).map(|n| (format!("a/{n}").into_bytes(), 0o100644));
    let default = JobLimits::default();
    for limits in [
        JobLimits {
            items: 5,
            ..default
        },
        JobLimits {
            name_bytes: 20,
            ..default
        },
    ] {
        let fake = Fake::new()
            .dir("/d")
            .behaviour(Behaviour::Entries(entries.clone().collect()));
        let (client, _control) = start(fake, limited(limits)).await;

        let outcome = run(&client, &["/d"], &Hooks::new()).await;

        assert_eq!(
            outcome.ending,
            Ending::Failed(SftpError::JobTooLarge),
            "{limits:?}"
        );
    }
}

#[tokio::test]
async fn a_folder_that_never_brings_an_entry_fails_alone() {
    let fake = Fake::new()
        .dir("/d/endless")
        .behaviour(Behaviour::EmptyReplies);
    let (client, control) = start(fake, short()).await;

    let outcome = run(&client, &["/d/endless"], &Hooks::new()).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert_eq!(control.readdirs(), 100);
    assert!(control.exists("/d/endless"));
    let report = outcome.report.lines.join("\n");
    assert!(report.contains("/d/endless"), "{report}");
    assert!(
        report.contains(&SftpError::ListingFailed.to_string()),
        "{report}"
    );
}

#[tokio::test]
async fn empty_replies_only_count_in_a_row() {
    let fake = Fake::new().dir("/d").behaviour(Behaviour::GappedListing {
        empty: 99,
        rounds: 3,
    });
    let (client, control) = start(fake, short()).await;

    let outcome = run(&client, &["/d"], &Hooks::new()).await;

    // The three made-up files are not in the tree, so removing them fails; the read did not.
    assert_eq!(outcome.ending, Ending::Done);
    assert_eq!(control.readdirs(), 301);
    assert_eq!(outcome.report.lines.len(), 3, "{:?}", outcome.report.lines);
}

#[tokio::test]
async fn a_folder_with_an_unusable_name_is_kept_and_reported() {
    let long = format!("/d/tree/odd/{}", "x".repeat(1025));
    let fake = Fake::new()
        .file("/d/tree/a", b"1".to_vec())
        .file("/d/tree/odd/b", b"2".to_vec())
        .file(&long, b"3".to_vec())
        .file("/d/tree/sub/c", b"4".to_vec());
    let (client, control) = start(fake, short()).await;

    let outcome = run(&client, &["/d/tree"], &Hooks::new()).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert!(control.exists(&long));
    assert!(control.exists("/d/tree/odd"));
    assert!(control.exists("/d/tree"));
    for gone in ["/d/tree/a", "/d/tree/odd/b", "/d/tree/sub"] {
        assert!(!control.exists(gone), "{gone}");
    }
    // The name that was left out, and the folder that stays because of it; its parent stays
    // without a further line.
    let lines = &outcome.report.lines;
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(lines[0].contains("/d/tree/odd") && lines[0].contains("xxxx"));
    assert!(lines[1].starts_with("/d/tree/odd"), "{lines:?}");
    assert!(lines.iter().all(|line| line.len() < 700), "{lines:?}");
}

#[tokio::test]
async fn a_path_that_would_be_too_long_is_left_out() {
    let deep = format!("/d{}", format!("/{}", "y".repeat(1000)).repeat(4));
    let too_long = format!("{deep}/{}", "z".repeat(100));
    let fake = Fake::new().file(&too_long, Vec::new());
    let (client, control) = start(fake, short()).await;

    let outcome = run(&client, &["/d"], &Hooks::new()).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert!(control.exists(&too_long));
    assert_eq!(control.changes(), Vec::<String>::new());
    let lines = &outcome.report.lines;
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(lines.iter().all(|line| line.len() < 700), "{lines:?}");
}

#[tokio::test]
async fn report_lines_show_no_control_characters() {
    let fake = Fake::new()
        .file("/d/a\n\u{202e}b", Vec::new())
        .behaviour(Behaviour::Refuse("/d/a\n\u{202e}b".into()));
    let (client, _control) = start(fake, short()).await;

    let outcome = run(&client, &["/d"], &Hooks::new()).await;

    let lines = &outcome.report.lines;
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].starts_with("/d/a\u{fffd}\u{fffd}b"), "{lines:?}");
}

#[tokio::test]
async fn a_refused_item_is_reported_and_the_job_goes_on() {
    let fake = tree().behaviour(Behaviour::Refuse(b"/d/tree/sub/deeper/b".to_vec()));
    let (client, control) = start(fake, short()).await;

    let outcome = run(&client, &["/d/tree"], &Hooks::new()).await;

    assert_eq!(outcome.ending, Ending::Done);
    let lines = &outcome.report.lines;
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].starts_with("/d/tree/sub/deeper/b"), "{lines:?}");
    assert!(lines[0].contains(&SftpError::PermissionDenied.to_string()));
    assert!(control.exists("/d/tree/sub/deeper/b"));
    assert!(!control.exists("/d/tree/a"));
    assert_eq!(control.changes(), ["remove /d/tree/a"]);
}

#[tokio::test]
async fn an_unreadable_folder_is_kept_and_reported() {
    let fake = tree().mode("/d/tree/sub", 0);
    let (client, control) = start(fake, short()).await;

    let outcome = run(&client, &["/d/tree"], &Hooks::new()).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert!(control.exists("/d/tree/sub/deeper/b"));
    assert_eq!(control.changes(), ["remove /d/tree/a"]);
    let report = outcome.report.lines.join("\n");
    assert!(
        report.contains(&SftpError::PermissionDenied.to_string()),
        "{report}"
    );
}

#[tokio::test]
async fn targets_that_are_not_there_or_cannot_be_named_are_reported() {
    let (client, control) = start(tree(), short()).await;

    // `/d/tree/..` would be the folder that holds the selection.
    let targets = ["/", "/d/tree/..", "/d/tree/sub/.", "/d/none", "/d/tree/a"];
    let outcome = run(&client, &targets, &Hooks::new()).await;

    assert_eq!(outcome.ending, Ending::Done);
    assert_eq!(outcome.report.lines.len(), 4, "{:?}", outcome.report.lines);
    assert_eq!(control.changes(), ["remove /d/tree/a"]);
}

#[tokio::test]
async fn an_entry_without_a_type_is_looked_up() {
    let fake = linked().behaviour(Behaviour::UntypedListing);
    let (client, control) = start(fake, short()).await;

    let outcome = run(&client, &["/d/tree"], &Hooks::new()).await;

    done_without_report(&outcome);
    assert!(!control.exists("/d/tree"));
    assert_kept(&control);
}

#[tokio::test]
async fn cancel_stops_a_delete() {
    let fake = (1..=5).fold(Fake::new(), |fake, n| {
        fake.file(format!("/d/f{n}"), Vec::new())
    });
    let (client, control) = start(fake, short()).await;
    let hooks = Hooks::new();
    let cancel = hooks.cancel().clone();
    let hooks = hooks.on_progress(move |progress| {
        if progress.files_done == 2 {
            cancel.cancel();
        }
    });
    let targets = ["/d/f1", "/d/f2", "/d/f3", "/d/f4", "/d/f5"];

    let outcome = run(&client, &targets, &hooks).await;

    assert_eq!(outcome.ending, Ending::Cancelled);
    assert_eq!(control.changes().len(), 2);
    let left = targets.iter().filter(|t| control.exists(t)).count();
    assert_eq!(left, 3);
    assert!(!client.is_lost());
}

#[tokio::test]
async fn a_job_cancelled_before_it_starts_asks_nothing() {
    let (client, control) = start(tree(), short()).await;
    let hooks = Hooks::new();
    hooks.cancel().cancel();

    let outcome = run(&client, &["/d/tree"], &hooks).await;

    assert_eq!(outcome.ending, Ending::Cancelled);
    assert_eq!(control.opened(), 0);
    assert_eq!(control.changes(), Vec::<String>::new());
}

#[tokio::test]
async fn cancel_ends_a_job_that_waits_for_the_server() {
    for stalled in [Op::Lstat, Op::Opendir, Op::Readdir, Op::Remove, Op::Rmdir] {
        let fake = Fake::new()
            .file("/d/tree/a", Vec::new())
            .dir("/d/tree/empty")
            .behaviour(Behaviour::Stall(stalled));
        // The default request timeout is far above the test's patience.
        let (client, _control) = start(fake, SftpOptions::default()).await;
        let hooks = Hooks::new();
        let cancel = hooks.cancel().clone();
        let canceller = tokio::spawn(async move {
            sleep(Duration::from_millis(100)).await;
            cancel.cancel();
        });

        let outcome = run(&client, &["/d/tree"], &hooks).await;

        assert_eq!(outcome.ending, Ending::Cancelled, "{stalled:?}");
        assert!(!client.is_lost(), "{stalled:?}");
        canceller.await.unwrap();
    }
}

#[tokio::test]
async fn a_cut_connection_fails_the_job() {
    let (client, control) = start(tree(), short()).await;
    let control = Arc::new(control);
    let hooks = Hooks::new().on_progress({
        let control = control.clone();
        move |progress| {
            if progress.files_done == 1 {
                control.cut();
            }
        }
    });

    let outcome = run(&client, &["/d/tree"], &hooks).await;

    let Ending::Failed(error) = outcome.ending else {
        panic!("{:?}", outcome.ending);
    };
    assert!(error.is_lost(), "{error:?}");
    assert!(control.exists("/d/tree"));
}

#[tokio::test]
async fn a_server_that_falls_silent_fails_the_job() {
    for stalled in [Op::Lstat, Op::Readdir, Op::Remove] {
        let fake = tree().behaviour(Behaviour::Stall(stalled));
        let (client, _control) = start(fake, short()).await;

        let outcome = run(&client, &["/d/tree"], &Hooks::new()).await;

        assert_eq!(
            outcome.ending,
            Ending::Failed(SftpError::TimedOut),
            "{stalled:?}"
        );
        assert!(client.is_lost());
    }
}
