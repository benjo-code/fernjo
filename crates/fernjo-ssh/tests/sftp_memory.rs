//! Peak memory of the SFTP engines (M16): a listing far above the cap and a large transfer each
//! way stay bounded, whatever the server sends and however large the file is. A counting global
//! allocator measures the peak of bytes held during each call; the tests run one at a time
//! (`LOCK`) so they do not count each other's allocations.
//!
//! The fake server runs in the same process and is counted too. It holds no file content here: it
//! makes up what it serves and only counts what is written, a packet at a time.

mod sftp_support;

use std::alloc::{GlobalAlloc, Layout, System};
use std::fs;
use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::Duration;

use fernjo_ssh::sftp::{Ending, RemotePath, SftpOptions, download, upload};
use sftp_support::{Behaviour, Fake, Hooks, start};
use tokio::sync::Mutex;
use tokio::time::timeout;

struct Counting;

static CURRENT: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn grow(by: usize) {
    let now = CURRENT.fetch_add(by, SeqCst) + by;
    PEAK.fetch_max(now, SeqCst);
}

// SAFETY: every call is forwarded to `System`; only the byte counters are added.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            grow(layout.size());
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        unsafe { System.dealloc(p, layout) };
        CURRENT.fetch_sub(layout.size(), SeqCst);
    }
    unsafe fn realloc(&self, p: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let q = unsafe { System.realloc(p, layout, new_size) };
        if !q.is_null() {
            if new_size > layout.size() {
                grow(new_size - layout.size());
            } else {
                CURRENT.fetch_sub(layout.size() - new_size, SeqCst);
            }
        }
        q
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

static LOCK: Mutex<()> = Mutex::const_new(());

/// Peak bytes held above the level at the start while `work` runs.
async fn peak_during<T>(work: impl Future<Output = T>) -> (T, usize) {
    let base = CURRENT.load(SeqCst);
    PEAK.store(base, SeqCst);
    let out = work.await;
    (out, PEAK.load(SeqCst).saturating_sub(base))
}

const MIB: u64 = 1024 * 1024;
/// A file far larger than what may be held of it.
const LARGE: u64 = 256 * MIB;
const MOST: usize = 32 * 1024 * 1024;
const WAIT: Duration = Duration::from_secs(600);

fn path(text: &str) -> RemotePath {
    RemotePath::new(text.as_bytes().to_vec()).unwrap()
}

/// Progress is not kept: the recording of [`Hooks`] would count against the engine.
struct Quiet(Hooks);

impl fernjo_ssh::sftp::JobHooks for Quiet {
    fn progress(&self, _now: &fernjo_ssh::sftp::Progress) {}

    fn ask_overwrite(
        &self,
        question: fernjo_ssh::sftp::OverwriteQuestion,
    ) -> impl Future<Output = fernjo_ssh::sftp::Overwrite> + Send {
        self.0.ask_overwrite(question)
    }

    fn cancel(&self) -> &fernjo_ssh::sftp::Cancel {
        self.0.cancel()
    }
}

#[tokio::test]
async fn a_listing_far_above_the_cap_stays_bounded() {
    let _guard = LOCK.lock().await;
    let fake = Fake::new().behaviour(Behaviour::EndlessListing);
    let (client, _control) = start(fake, SftpOptions::default()).await;
    let root = path("/");

    let (listing, peak) = peak_during(timeout(WAIT, client.list(&root))).await;

    let listing = listing.expect("the listing ends").unwrap();
    assert!(listing.truncated);
    assert_eq!(listing.entries.len(), 10_000);
    eprintln!("endless listing: peak {peak} bytes");
    assert!(peak < MOST, "peak {peak} bytes");
}

#[tokio::test]
async fn a_large_download_and_upload_stay_bounded() {
    let _guard = LOCK.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::new()
        .dir("/up")
        .generated("/large", LARGE)
        .behaviour(Behaviour::CountWrites);
    let (client, control) = start(fake, SftpOptions::default()).await;
    let hooks = Quiet(Hooks::new());
    let sources = [path("/large")];

    let job = download(&client, &sources, dir.path(), &hooks);
    let (outcome, down) = peak_during(timeout(WAIT, job)).await;

    let outcome = outcome.expect("the download ends");
    assert_eq!(outcome.ending, Ending::Done);
    assert_eq!(outcome.report.lines, Vec::<String>::new());
    let arrived = dir.path().join("large");
    assert_eq!(fs::metadata(&arrived).unwrap().len(), LARGE);
    fs::remove_file(&arrived).unwrap();

    // A file of this length that takes no room on most file systems.
    let local = dir.path().join("sparse");
    fs::File::create(&local).unwrap().set_len(LARGE).unwrap();
    let sources = [local];
    let target = path("/up");

    let job = upload(&client, &sources, &target, &hooks);
    let (outcome, up) = peak_during(timeout(WAIT, job)).await;

    let outcome = outcome.expect("the upload ends");
    assert_eq!(outcome.ending, Ending::Done);
    assert_eq!(outcome.report.lines, Vec::<String>::new());
    assert_eq!(control.written_bytes(), LARGE);
    assert!(control.exists("/up/sparse"));
    eprintln!("download of {LARGE} bytes: peak {down} bytes");
    eprintln!("upload of {LARGE} bytes: peak {up} bytes");
    assert!(down < MOST, "download peak {down} bytes");
    assert!(up < MOST, "upload peak {up} bytes");
}
