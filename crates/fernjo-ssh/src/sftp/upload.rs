//! Upload: walks everything chosen here, then writes it into a folder on the server.
//!
//! Nothing on the server is destroyed without the user's answer. A file is written under a new
//! temporary name and gets its own name only when every write is confirmed and the file is closed.
//! A file that is there is replaced only with the user's answer, and only if it is still the one
//! that was asked about; neither what the job wrote itself nor what the server finds under a name
//! it does not list is replaced or merged into at all. Nothing is written through a link, except
//! that a link to a file, where a file goes, leads to the file that is replaced.
//!
//! SFTP names no file but by its path, so a check and the step after it are two requests: what
//! another program on the server does in between is not seen.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, RandomState};
use std::io;
use std::path::PathBuf;

use tokio::io::{AsyncReadExt, AsyncSeekExt};

use super::client::OpenHandle;
use super::job::{COMMIT_ATTEMPTS, NUMBER_ATTEMPTS, Overwrites, Renamed, Side, Stop, shown};
use super::local::folded;
use super::source::{Source, Sources, walk_sources};
use super::walk::for_each_entry;
use super::window::Window;
use super::{
    CHUNK_LEN, EntryKind, JobHooks, MAX_ABOVE_ANNOUNCED, MAX_PATH_LEN, MAX_TEMP_NAME_LEN,
    NameClaims, Outcome, OverwriteQuestion, Platform, Progress, REQUESTS_IN_FLIGHT, RemotePath,
    Report, SftpClient, SftpError, Stat, display_name, temp_name,
};

/// Uploads `sources`, with everything in them, into the folder `target` on the server.
///
/// A source that is a link is followed; links inside a source folder and special files are left
/// out. Existing folders are merged; for an existing file the hooks are asked, and a replaced file
/// keeps its permissions. An item that fails is named in the report and the job goes on; nothing
/// is written unless the whole job is within the limits of the client.
///
/// A job that fails or is cancelled removes its temporary file; where it cannot, the report names
/// it. Dropping the future removes the temporary file from a task of its own. Where the server
/// offers no rename that replaces, a file is replaced by removing it first; should the new one not
/// take its name then, it is kept under its temporary name. These two steps, once begun, run in a
/// task of their own and are finished also when the future is dropped.
///
/// A replacement gets the old file's permission bits, never setuid, setgid or sticky; the report
/// says at its end how many files that was. It also names there every file that was replaced
/// through a link, because the question about it names only the link.
pub async fn upload<H: JobHooks>(
    client: &SftpClient,
    sources: &[PathBuf],
    target: &RemotePath,
    hooks: &H,
) -> Outcome {
    let mut report = Report::default();
    let mut dropped = Dropped::default();
    let mut linked = Report::default();
    let result = run(
        client,
        sources,
        target,
        hooks,
        &mut report,
        &mut dropped,
        &mut linked,
    )
    .await;
    // After what failed, so that these lines push no failure out of the report.
    dropped.tell(&mut report);
    report.append(linked);
    Outcome::new(result, report)
}

/// The replacements that did not get the setuid, setgid or sticky bits of the old file: one line
/// for all of them, at the end, so that they push no failure out of the report.
#[derive(Default)]
struct Dropped {
    count: u64,
    /// The local name of the first, fit to be shown.
    first: String,
}

impl Dropped {
    fn add(&mut self, local: &str) {
        if self.count == 0 {
            self.first = shown(local.as_bytes());
        }
        self.count += 1;
    }

    fn tell(self, report: &mut Report) {
        let first = self.first;
        match self.count {
            0 => {}
            1 => report.push(format!(
                "{first}: uploaded; the setuid, setgid and sticky bits of the file it was to \
                 replace were not set."
            )),
            count => report.push(format!(
                "{count} files were uploaded, the first being {first}; the setuid, setgid and \
                 sticky bits of the files they were to replace were not set."
            )),
        }
    }
}

async fn run<H: JobHooks>(
    client: &SftpClient,
    sources: &[PathBuf],
    target: &RemotePath,
    hooks: &H,
    report: &mut Report,
    dropped: &mut Dropped,
    linked: &mut Report,
) -> Result<(), SftpError> {
    let sources = walk_sources(sources, client.limits(), hooks, report).await?;
    let mut progress = Progress::default();
    for item in sources.items.iter().filter(|item| !item.folder) {
        progress.files_total += 1;
        progress.bytes_total = progress.bytes_total.saturating_add(item.size);
    }
    hooks.progress(&progress);
    // Where the target really is, to know a file again that a link leads to. Everything is still
    // written under the path the user saw.
    let resolved = hooks
        .cancel()
        .stop(client.real_path(target.as_bytes().to_vec()))
        .await;
    let real = match resolved {
        Ok(real) => real,
        Err(error) if error.is_lost() || error == SftpError::Cancelled => return Err(error),
        Err(_) => target.clone(),
    };
    let mut job = Job {
        client,
        hooks,
        report,
        dropped,
        linked,
        progress,
        claims: NameClaims::new(Platform::Linux),
        overwrites: Overwrites::default(),
        written: Written {
            hasher: RandomState::new(),
            paths: HashSet::new(),
            alike: HashSet::new(),
            target: target.clone(),
            real,
        },
        listed: Listed::default(),
        folders: HashMap::new(),
        target: target.clone(),
    };
    for (index, item) in sources.items.iter().enumerate() {
        if hooks.cancel().is_cancelled() {
            return Err(SftpError::Cancelled);
        }
        // Items are addressed by `u32`, as the walk sees to.
        job.item(&sources, index as u32, item).await?;
    }
    hooks.progress(&job.progress);
    Ok(())
}

/// What goes to a name on the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    File,
    Folder,
}

/// What the user, or the lack of anything there, allows at a place.
#[derive(Debug, Clone, Copy)]
enum Approval {
    /// Nothing is there.
    New,
    /// A folder is there.
    Merge,
    /// This file is there and is to be replaced; `linked` when the item's name is a link to it.
    Replace { stat: Stat, linked: bool },
}

/// Where an item goes.
struct Place {
    /// The item's name in its folder.
    entry: RemotePath,
    /// What is written: `entry`, or the file the link there points to.
    path: RemotePath,
    approval: Approval,
}

/// The name of one item while its place is looked for.
struct Name {
    /// The name it gets: its own, or that with a number.
    given: Vec<u8>,
    renamed: Option<Renamed>,
}

/// Whether what was approved is still there.
enum Verdict {
    /// Nothing is at the path.
    Free,
    /// The file that is to be replaced.
    Same,
    Changed,
}

/// One item and where it goes.
struct Current<'a> {
    index: u32,
    item: &'a Source,
    /// The number its names are claimed under: one for each folder.
    claim: u32,
    /// The folder on the server it goes into.
    folder: RemotePath,
    /// Its path here, for the report.
    local: String,
}

/// A folder on the server that items of the job go into.
struct Made {
    path: RemotePath,
    /// The number of questions asked when it, and all above it below the target, were last known
    /// to be real folders.
    checked: u64,
}

/// How a replacement in two steps ended.
enum TwoSteps {
    Done,
    /// The old file is still there; `left` when the temporary file may be there too.
    Kept {
        error: SftpError,
        left: bool,
    },
    /// The channel was lost while the old file was removed.
    RemovalLost(SftpError),
    /// The old file is gone; the new one did not take its name, or is not known to have.
    RenameFailed(SftpError),
}

/// The paths this job gave to a file or used as a folder: none of them is written to again. Only
/// hashes are kept; two paths with one hash would cost a number in a name, nothing else.
///
/// A link may name a file in another way than the job did, where the server takes both for one:
/// each path is also kept with letter case and Unicode form folded, for what a link leads to.
struct Written {
    hasher: RandomState,
    paths: HashSet<u64>,
    alike: HashSet<u64>,
    /// The target folder as given, and as the server resolves it.
    target: RemotePath,
    real: RemotePath,
}

impl Written {
    /// `path` as it reads under the resolved target folder; a link's target is named that way.
    fn resolved(&self, path: &RemotePath) -> Option<RemotePath> {
        let target = match self.target.as_bytes() {
            b"/" => &b""[..],
            target => target,
        };
        let below = path.as_bytes().strip_prefix(target)?;
        if !below.starts_with(b"/") {
            return None;
        }
        RemotePath::new([self.real.as_bytes(), below].concat()).ok()
    }

    fn insert(&mut self, path: &RemotePath) {
        for path in std::iter::once(path.clone()).chain(self.resolved(path)) {
            self.paths.insert(self.hasher.hash_one(&path));
            self.alike.insert(self.hash_alike(&path));
        }
    }

    fn contains(&self, path: &RemotePath) -> bool {
        self.either(path, |path| {
            self.paths.contains(&self.hasher.hash_one(path))
        })
    }

    /// Like [`Self::contains`], but also true for a path that only differs in letter case or
    /// Unicode form.
    fn contains_alike(&self, path: &RemotePath) -> bool {
        self.either(path, |path| self.alike.contains(&self.hash_alike(path)))
    }

    fn either(&self, path: &RemotePath, has: impl Fn(&RemotePath) -> bool) -> bool {
        has(path) || self.resolved(path).is_some_and(|path| has(&path))
    }

    fn hash_alike(&self, path: &RemotePath) -> u64 {
        // The widest of the foldings that are known: that of macOS.
        let folded = folded(path.as_bytes(), Platform::MacOs);
        self.hasher.hash_one(folded)
    }
}

/// The names of the folders that were asked about, as hashes. All of them together are at most as
/// many as the items of one job.
#[derive(Default)]
struct Listed {
    hasher: RandomState,
    folders: HashMap<RemotePath, HashSet<u64>>,
    names: usize,
}

/// One upload.
struct Job<'a, H> {
    client: &'a SftpClient,
    hooks: &'a H,
    report: &'a mut Report,
    dropped: &'a mut Dropped,
    /// A line for each file that was replaced through a link.
    linked: &'a mut Report,
    progress: Progress,
    claims: NameClaims,
    overwrites: Overwrites,
    written: Written,
    listed: Listed,
    /// The remote folder of every folder item that got one.
    folders: HashMap<u32, Made>,
    /// The chosen folder.
    target: RemotePath,
}

impl<H: JobHooks> Job<'_, H> {
    /// Handles one item. An error ends the job.
    async fn item(
        &mut self,
        sources: &Sources,
        index: u32,
        item: &Source,
    ) -> Result<(), SftpError> {
        // A chosen entry goes into the target folder. What is in a folder that was not made, or
        // not merged into, is left out; that folder has its report line.
        let (claim, folder) = match item.parent {
            None => (0, self.target.clone()),
            Some(parent) => match self.folders.get(&parent) {
                Some(made) => (parent + 1, made.path.clone()),
                None => return Ok(()),
            },
        };
        let current = Current {
            index,
            item,
            claim,
            folder,
            local: sources.shown_path(index),
        };
        let name = Name {
            given: self.claims.claim(claim, item.name.clone()),
            renamed: None,
        };
        self.progress.current = display_name(&item.name);
        self.hooks.progress(&self.progress);
        let done = if item.folder {
            self.folder(&current, name).await
        } else {
            self.file(sources, &current, name).await
        };
        self.report.settle(current.local.as_bytes(), done)
    }

    /// Says under which name an item was uploaded, if that is not its own.
    fn tell_name(&mut self, current: &Current<'_>, name: &Name) {
        if name.given == current.item.name {
            return;
        }
        let why = Renamed::why(name.renamed, Side::There);
        let given = shown(&name.given);
        self.report.about(
            current.local.as_bytes(),
            &format!("uploaded as \"{given}\", because {why}."),
        );
    }

    /// What is at `path`, a link itself.
    async fn look(&self, path: &RemotePath) -> Result<Option<Stat>, Stop> {
        let stat = self.hooks.cancel().stop(self.client.lstat(path)).await?;
        Ok(stat)
    }

    /// Sees to it that nothing goes into the folder of the item `parent` through something that
    /// took its place, or the place of one above it, while a question was open.
    async fn ensure_chain(&mut self, parent: Option<u32>) -> Result<(), Stop> {
        let asked = self.overwrites.asked();
        // The target folder is the user's own choice, link or not.
        let Some(made) = parent.and_then(|parent| self.folders.get(&parent)) else {
            return Ok(());
        };
        if made.checked == asked {
            return Ok(());
        }
        let path = made.path.clone();
        self.check_chain(&path).await?;
        if let Some(made) = parent.and_then(|parent| self.folders.get_mut(&parent)) {
            made.checked = asked;
        }
        Ok(())
    }

    /// Every folder below the target down to `folder` must still be a real folder.
    async fn check_chain(&self, folder: &RemotePath) -> Result<(), Stop> {
        let mut chain = folder.crumbs();
        chain.retain(|at| at.as_bytes().len() > self.target.as_bytes().len());
        for at in chain {
            if !matches!(self.look(&at).await?, Some(stat) if stat.kind == EntryKind::Folder) {
                return Err(Stop::Item(
                    "Not uploaded, a link or something else took the place of its folder."
                        .to_owned(),
                ));
            }
        }
        Ok(())
    }

    /// Whether the folder of `path` lists an entry of exactly this name. A server whose file
    /// system takes other names for the same file (letter case, Unicode form, short names) finds
    /// something under a name it does not list. The folder is read again before the answer is no.
    async fn is_listed(&mut self, path: &RemotePath) -> Result<bool, Stop> {
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
            return Ok(false);
        };
        let wanted = self.listed.hasher.hash_one(name);
        if self
            .listed
            .folders
            .get(&folder)
            .is_some_and(|names| names.contains(&wanted))
        {
            return Ok(true);
        }
        let names = self.names_of(&folder).await.map_err(|error| {
            if error.is_lost() || error == SftpError::Cancelled {
                return Stop::Job(error);
            }
            Stop::Item(format!(
                "Not uploaded, it could not be checked under which name the file there is, so it \
                 was left as it is. {error}"
            ))
        })?;
        let listed = names.contains(&wanted);
        let most = self.client.limits().items;
        if let Some(old) = self.listed.folders.remove(&folder) {
            self.listed.names -= old.len();
        }
        if self.listed.names + names.len() > most {
            self.listed.folders.clear();
            self.listed.names = 0;
        }
        self.listed.names += names.len();
        self.listed.folders.insert(folder, names);
        Ok(listed)
    }

    /// The hashes of the names in `folder`.
    async fn names_of(&self, folder: &RemotePath) -> Result<HashSet<u64>, SftpError> {
        let cancel = self.hooks.cancel();
        let handle = cancel.stop(self.client.open_folder(folder)).await?;
        let most = self.client.limits().items;
        let hasher = &self.listed.hasher;
        let mut names = HashSet::new();
        let mut seen = 0_usize;
        for_each_entry(self.client, cancel, &handle, |file| {
            seen += 1;
            if seen > most {
                return Err(SftpError::ListingFailed);
            }
            names.insert(hasher.hash_one(file.filename.as_bytes()));
            Ok(())
        })
        .await?;
        Ok(names)
    }

    /// The file the link at `link` points to. The server's answers have to agree: what it names
    /// must be a regular file, not a link, and look like what it finds through the link.
    async fn link_target(&self, link: &RemotePath) -> Result<(RemotePath, Stat), Stop> {
        let cancel = self.hooks.cancel();
        let followed = cancel.stop(self.client.stat(link)).await?;
        let followed = match followed {
            Some(stat) if stat.kind == EntryKind::File => stat,
            Some(stat) if stat.kind == EntryKind::Folder => {
                return Err(Stop::Item(
                    "Not uploaded, a link to a folder is in the way of this file.".to_owned(),
                ));
            }
            Some(_) => {
                return Err(Stop::Item(
                    "Not uploaded, a link to something that is not a file is in the way."
                        .to_owned(),
                ));
            }
            None => {
                return Err(Stop::Item(
                    "Not uploaded, the link in the way points nowhere.".to_owned(),
                ));
            }
        };
        let unclear = || {
            Stop::Item(
                "Not uploaded, the server did not say reliably which file the link points to."
                    .to_owned(),
            )
        };
        let resolved = cancel
            .stop(self.client.real_path(link.as_bytes().to_vec()))
            .await;
        let path = match resolved {
            Ok(path) => path,
            Err(error) if error.is_lost() || error == SftpError::Cancelled => {
                return Err(Stop::Job(error));
            }
            Err(_) => return Err(unclear()),
        };
        if path == *link || self.look(&path).await? != Some(followed) {
            return Err(unclear());
        }
        Ok((path, followed))
    }

    /// Where an item goes in `folder`, asking about a file that is there; `None` when the user
    /// wants that file kept.
    async fn place(
        &mut self,
        current: &Current<'_>,
        name: &mut Name,
    ) -> Result<Option<Place>, Stop> {
        let Current {
            item,
            claim,
            folder,
            ..
        } = current;
        let (item, claim) = (*item, *claim);
        let kind = if item.folder {
            Kind::Folder
        } else {
            Kind::File
        };
        let in_the_way = |what: &str| Stop::Item(format!("Not uploaded, {what}."));
        for _ in 0..NUMBER_ATTEMPTS {
            let entry = folder
                .join(&name.given)
                .map_err(|_| in_the_way("its path on the server would be too long"))?;
            let Some(stat) = self.look(&entry).await? else {
                return Ok(Some(Place {
                    path: entry.clone(),
                    entry,
                    approval: Approval::New,
                }));
            };
            // A numbered name is the job's own idea: it only ever takes a free one.
            if name.given != item.name {
                name.given = self.claims.claim(claim, item.name.clone());
                continue;
            }
            if self.written.contains(&entry) {
                name.renamed = Some(Renamed::Own);
            } else if !self.is_listed(&entry).await? {
                name.renamed = Some(Renamed::Alias);
            } else {
                let (path, stat, linked) = match (kind, stat.kind) {
                    (Kind::Folder, EntryKind::Folder) => {
                        return Ok(Some(Place {
                            path: entry.clone(),
                            entry,
                            approval: Approval::Merge,
                        }));
                    }
                    (Kind::Folder, EntryKind::Link) => {
                        return Err(in_the_way(
                            "a link is in the way, and a folder is never uploaded through a \
                             link; open the link and upload into it",
                        ));
                    }
                    (Kind::Folder, EntryKind::File) => {
                        return Err(in_the_way("a file is in the way of this folder"));
                    }
                    (Kind::File, EntryKind::Folder) => {
                        return Err(in_the_way("a folder is in the way of this file"));
                    }
                    (Kind::File, EntryKind::File) => (entry.clone(), stat, false),
                    (Kind::File, EntryKind::Link) => {
                        let (path, stat) = self.link_target(&entry).await?;
                        (path, stat, true)
                    }
                    (_, EntryKind::Other) => {
                        return Err(in_the_way(
                            "something that is not a file or folder is in the way",
                        ));
                    }
                };
                // The file behind a link is held to the same rules as any other.
                if linked && self.written.contains_alike(&path) {
                    name.renamed = Some(Renamed::Own);
                } else if linked && !self.is_listed(&path).await? {
                    name.renamed = Some(Renamed::Alias);
                } else {
                    let question = OverwriteQuestion {
                        name: display_name(&name.given),
                        link_target: linked,
                    };
                    if !self.overwrites.replace(self.hooks, question).await? {
                        return Ok(None);
                    }
                    return Ok(Some(Place {
                        entry,
                        path,
                        approval: Approval::Replace { stat, linked },
                    }));
                }
            }
            name.given = self.claims.claim(claim, item.name.clone());
        }
        Err(in_the_way("no free name was found for it"))
    }

    /// Makes the remote folder of a folder item, or takes the one that is there.
    async fn folder(&mut self, current: &Current<'_>, mut name: Name) -> Result<(), Stop> {
        for attempt in 1..=COMMIT_ATTEMPTS {
            if attempt > 1 {
                self.check_chain(&current.folder).await?;
            }
            self.ensure_chain(current.item.parent).await?;
            let Some(place) = self.place(current, &mut name).await? else {
                break;
            };
            if matches!(place.approval, Approval::New) {
                let made = self.client.make_folder(&place.path);
                match self.hooks.cancel().stop(made).await {
                    Ok(()) => {}
                    Err(error) if error.is_lost() || error == SftpError::Cancelled => {
                        return Err(Stop::Job(error));
                    }
                    Err(error) => {
                        if self.look(&place.path).await?.is_some() {
                            // Something appeared meanwhile: look again.
                            continue;
                        }
                        return Err(Stop::Item(format!(
                            "Not uploaded, the folder could not be made. {error}"
                        )));
                    }
                }
            }
            self.written.insert(&place.path);
            let made = Made {
                path: place.path,
                checked: self.overwrites.asked(),
            };
            self.folders.insert(current.index, made);
            self.tell_name(current, &name);
            return Ok(());
        }
        Err(Stop::Item(
            "Not uploaded, the target kept changing.".to_owned(),
        ))
    }

    /// Uploads one file.
    async fn file(
        &mut self,
        sources: &Sources,
        current: &Current<'_>,
        mut name: Name,
    ) -> Result<(), Stop> {
        // Opened before anything happens on the server: a file that is gone changes nothing there.
        let location = sources
            .location(current.index)
            .ok_or(SftpError::InvalidPath)?;
        let opened = self
            .hooks
            .cancel()
            .stop(async { Ok(tokio::task::spawn_blocking(move || location.open()).await) })
            .await?;
        let (file, size) = opened
            .unwrap_or_else(|error| Err(io::Error::other(error)))
            .map_err(unread)?;
        let mut file = tokio::fs::File::from_std(file);
        self.progress.bytes_total = self
            .progress
            .bytes_total
            .saturating_sub(current.item.size)
            .saturating_add(size);
        let before = self.progress.bytes_done;
        for attempt in 1..=COMMIT_ATTEMPTS {
            if attempt > 1 {
                self.check_chain(&current.folder).await?;
                self.progress.bytes_done = before;
                self.hooks
                    .cancel()
                    .stop(async { Ok(file.rewind().await) })
                    .await?
                    .map_err(unread)?;
            }
            self.ensure_chain(current.item.parent).await?;
            // Ask before the transfer: a file that is to be kept costs nothing.
            let Some(place) = self.place(current, &mut name).await? else {
                return Err(Stop::skipped());
            };
            // Again, should a question have been asked just now.
            self.ensure_chain(current.item.parent).await?;
            if self.send(&mut file, size, &place, &current.local).await? {
                self.progress.files_done += 1;
                self.hooks.progress(&self.progress);
                self.tell_name(current, &name);
                return Ok(());
            }
        }
        Err(Stop::Item(
            "Not uploaded, the target kept changing.".to_owned(),
        ))
    }

    /// Writes the file to a temporary name next to its place and gives it that place. False when
    /// something else is there by then. The temporary file is gone afterwards, or the report names
    /// it.
    async fn send(
        &mut self,
        file: &mut tokio::fs::File,
        size: u64,
        place: &Place,
        local: &str,
    ) -> Result<bool, Stop> {
        let temp = temp_path(&place.path)?;
        // The permissions of the file that is replaced. While the new one is not complete, only
        // its owner gets any of them. Never setuid, setgid or sticky: the new file belongs to
        // whoever uploads it, and whoever made the old one would run it with those rights.
        let old = match place.approval {
            Approval::Replace { stat, .. } => stat.permissions,
            Approval::New | Approval::Merge => None,
        };
        let bits = old.map(|bits| bits & 0o777);
        let while_written = bits.map(|bits| bits & 0o700);
        // Should the job give up while the reply is under way, the file is removed once it comes.
        let made = self
            .hooks
            .cancel()
            .stop(self.client.create_file(&temp, while_written))
            .await;
        let mut part = match made {
            Ok(part) => part,
            Err(error) if error.is_lost() => {
                self.tell_left(local, &temp);
                return Err(Stop::Job(error));
            }
            Err(SftpError::Cancelled) => return Err(Stop::Job(SftpError::Cancelled)),
            Err(error) => {
                return Err(Stop::Item(format!(
                    "Not uploaded, no temporary file could be made in this folder, and a file is \
                     never written over where it is. {error}"
                )));
            }
        };
        let mut done = self.transfer(&part, file, size).await;
        if done.is_ok() {
            done = self.finish(&mut part, bits).await;
        }
        let done = match done {
            Ok(()) => self.commit(&mut part, &temp, place, local).await,
            Err(stop) => Err(stop),
        };
        // Does nothing once the file has its name, or is kept on purpose.
        if part.discard().await.is_err() {
            self.tell_left(local, &temp);
        }
        if matches!(done, Ok(true)) && old.is_some_and(|bits| bits & 0o7000 != 0) {
            self.dropped.add(local);
        }
        if matches!(done, Ok(true))
            && matches!(place.approval, Approval::Replace { linked: true, .. })
        {
            let target = shown(place.path.as_bytes());
            self.linked.about(
                local.as_bytes(),
                &format!("the file \"{target}\", which a link points to, was replaced."),
            );
        }
        done
    }

    fn tell_left(&mut self, local: &str, temp: &RemotePath) {
        let temp = shown(temp.as_bytes());
        self.report.about(
            local.as_bytes(),
            &format!("the temporary file \"{temp}\" may be left on the server."),
        );
    }

    /// Reads `file` and writes it to the open remote file, several requests at a time. Every write
    /// is confirmed when this returns.
    async fn transfer(
        &mut self,
        part: &OpenHandle,
        file: &mut tokio::fs::File,
        size: u64,
    ) -> Result<(), Stop> {
        let (client, hooks) = (self.client, self.hooks);
        let cancel = hooks.cancel();
        let most = size.saturating_add(MAX_ABOVE_ANNOUNCED);
        let mut buffer = vec![0; CHUNK_LEN as usize];
        // Keyed by the length of the write.
        let mut window = Window::new();
        let mut sent = 0_u64;
        let mut at_end = false;
        loop {
            while !at_end && window.len() < REQUESTS_IN_FLIGHT {
                let read = cancel
                    .stop(async { Ok(file.read(&mut buffer).await) })
                    .await?
                    .map_err(unread)?;
                if read == 0 {
                    at_end = true;
                    break;
                }
                // At most a chunk, so this fits.
                let len = read as u64;
                if sent.saturating_add(len) > most {
                    return Err(Stop::Item(
                        "Not uploaded, the file kept growing while it was read.".to_owned(),
                    ));
                }
                window.push_back(len, client.write_at(part, sent, &buffer[..read]));
                sent += len;
            }
            let reply = cancel.stop(async { Ok(window.next().await) }).await?;
            let Some((len, reply)) = reply else {
                break;
            };
            reply.map_err(|error| {
                unchanged(
                    error,
                    "Not uploaded, writing failed, so nothing was changed.",
                )
            })?;
            self.progress.bytes_done = self.progress.bytes_done.saturating_add(len);
            self.progress.bytes_total = self.progress.bytes_total.max(self.progress.bytes_done);
            hooks.progress(&self.progress);
        }
        if sent < size {
            return Err(Stop::Item(
                "Not uploaded, the file changed while it was read.".to_owned(),
            ));
        }
        Ok(())
    }

    /// Sets the permissions of the file that is replaced, after the writes, which may clear some
    /// of them, and closes the file.
    async fn finish(&self, part: &mut OpenHandle, bits: Option<u32>) -> Result<(), Stop> {
        let cancel = self.hooks.cancel();
        if let Some(bits) = bits {
            cancel
                .stop(self.client.set_permissions(part, bits))
                .await
                .map_err(|error| {
                    unchanged(
                        error,
                        "Not replaced, the new file could not get the permissions of the one \
                         there, which was left as it is.",
                    )
                })?;
        }
        cancel.stop(part.close()).await.map_err(|error| {
            unchanged(
                error,
                "Not uploaded, the server did not confirm the new file, so nothing was changed.",
            )
        })
    }

    async fn verify(&self, place: &Place) -> Result<Verdict, Stop> {
        let (approved, linked) = match place.approval {
            Approval::Replace { stat, linked } => (Some(stat), linked),
            Approval::New | Approval::Merge => (None, false),
        };
        if linked {
            let still = matches!(
                self.look(&place.entry).await?,
                Some(stat) if stat.kind == EntryKind::Link
            );
            if !still || self.link_target(&place.entry).await?.0 != place.path {
                return Ok(Verdict::Changed);
            }
        }
        Ok(match (self.look(&place.path).await?, approved) {
            // A link whose file is gone leads nowhere now.
            (None, _) if !linked => Verdict::Free,
            (Some(now), Some(approved)) if now == approved => Verdict::Same,
            _ => Verdict::Changed,
        })
    }

    /// Gives the temporary file its name, if what is there still is what was allowed. Once the
    /// first change is asked for it is waited for, also by a cancelled job, so that the report and
    /// the server agree.
    async fn commit(
        &mut self,
        part: &mut OpenHandle,
        temp: &RemotePath,
        place: &Place,
        local: &str,
    ) -> Result<bool, Stop> {
        let replace = match self.verify(place).await? {
            Verdict::Changed => return Ok(false),
            Verdict::Free => false,
            Verdict::Same => true,
        };
        if self.hooks.cancel().is_cancelled() {
            return Err(SftpError::Cancelled.into());
        }
        // Before the request: whatever its answer, the name may be this job's now.
        self.written.insert(&place.entry);
        self.written.insert(&place.path);
        if !replace {
            let renamed = self.client.rename_path(temp, &place.path).await;
            renamed.map_err(|error| {
                unchanged(
                    error,
                    "Not uploaded, the new file could not take its name, so nothing was changed.",
                )
            })?;
        } else if self.client.has_posix_rename() {
            let renamed = self.client.posix_rename(temp, &place.path).await;
            renamed.map_err(|error| {
                unchanged(
                    error,
                    "Not replaced, the new file could not take the name of the one there.",
                )
            })?;
        } else {
            return self.replace_in_two_steps(part, temp, place, local).await;
        }
        part.keep();
        Ok(true)
    }

    /// Replaces a file in two steps. Between them the new file may be the only one there is, so
    /// from the first step on it is not removed with the job any more. The steps run in a task of
    /// their own: a job that is dropped between them does not leave the name without a file.
    async fn replace_in_two_steps(
        &mut self,
        part: &mut OpenHandle,
        temp: &RemotePath,
        place: &Place,
        local: &str,
    ) -> Result<bool, Stop> {
        part.keep();
        let steps = remove_then_rename(self.client.clone(), temp.clone(), place.path.clone());
        // The task fails only on a panic or when the runtime is going away; how far it came is
        // unknown then.
        let ended = tokio::spawn(steps).await.unwrap_or_else(|_| {
            self.client.close();
            TwoSteps::RemovalLost(SftpError::Lost)
        });
        let kept = shown(temp.as_bytes());
        match ended {
            TwoSteps::Done => Ok(true),
            TwoSteps::Kept { error, left } => {
                if left {
                    self.tell_left(local, temp);
                }
                Err(unchanged(
                    error,
                    "Not replaced, the file there could not be removed, so it was left as it is.",
                ))
            }
            TwoSteps::RemovalLost(error) => {
                self.report.about(
                    local.as_bytes(),
                    &format!(
                        "the connection was lost while the file there was replaced; it may be \
                         gone, and the new one may be left as \"{kept}\"."
                    ),
                );
                Err(Stop::Job(error))
            }
            TwoSteps::RenameFailed(error) if error.is_lost() => {
                self.report.about(
                    local.as_bytes(),
                    &format!(
                        "the old file was removed, but it is not known whether the new one took \
                         its name; it may be left as \"{kept}\". {error}"
                    ),
                );
                Err(Stop::Job(error))
            }
            TwoSteps::RenameFailed(error) => Err(Stop::Item(format!(
                "the old file was removed, but the new one could not take its name; it was kept \
                 as \"{kept}\". {error}"
            ))),
        }
    }
}

/// Removes the file at `path` and gives the one at `temp` its name. Where the old file stays, the
/// new one goes; once the old one may be gone, the new one is left alone.
async fn remove_then_rename(client: SftpClient, temp: RemotePath, path: RemotePath) -> TwoSteps {
    match client.remove_file(&path).await {
        Ok(()) | Err(SftpError::NotFound) => {}
        Err(error) if error.is_lost() => return TwoSteps::RemovalLost(error),
        Err(error) => {
            let removed = client.remove_file(&temp).await;
            let left = !matches!(removed, Ok(()) | Err(SftpError::NotFound));
            return TwoSteps::Kept { error, left };
        }
    }
    match client.rename_path(&temp, &path).await {
        Ok(()) => TwoSteps::Done,
        Err(error) => TwoSteps::RenameFailed(error),
    }
}

/// The temporary name for the file that goes to `path`, in the same folder and as short as a name
/// and a path may be.
fn temp_path(path: &RemotePath) -> Result<RemotePath, Stop> {
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(SftpError::InvalidPath.into());
    };
    let room = MAX_PATH_LEN.saturating_sub(folder.as_bytes().len() + 1);
    let temp = temp_name(name, room.min(MAX_TEMP_NAME_LEN));
    Ok(folder.join(&temp)?)
}

/// A failed step that left the server's files as they were: `sentence` says so, unless the error
/// ends the job.
fn unchanged(error: SftpError, sentence: &str) -> Stop {
    match Stop::from(error) {
        Stop::Item(why) => Stop::Item(format!("{sentence} {why}")),
        job => job,
    }
}

fn unread(error: io::Error) -> Stop {
    Stop::Item(format!("Not uploaded, it could not be read: {error}."))
}
