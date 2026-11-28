//! Download: walks everything selected, then writes it into the chosen folder.
//!
//! The server is untrusted. Every name passes [`local_name`]; nothing is written through a link;
//! a file arrives in a temporary file next to its target and gets its name only when it is
//! complete; what is already there is replaced only with the user's answer, and neither what the
//! job wrote itself nor what is merely another name for something else is replaced at all.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use tokio::io::AsyncWriteExt;

use super::client::OpenHandle;
use super::job::{Overwrites, shown};
use super::target::{
    Approval, Blocked, Committed, Found, Identity, Listings, TempFile, check_folders, child,
    commit, create_temp, look,
};
use super::walk::{Item, Walk, walk};
use super::window::Window;
use super::{
    CHUNK_LEN, EntryKind, JobHooks, MAX_ABOVE_ANNOUNCED, NameClaims, NameRefusal, Outcome,
    OverwriteQuestion, Platform, Progress, REQUESTS_IN_FLIGHT, RemotePath, Report, SftpClient,
    SftpError, display_name, local_name,
};

/// Numbered names that are tried when the ones before them are taken on the disk.
const NUMBER_ATTEMPTS: u32 = 10_000;
/// How often a target may turn into something else just before the file gets its name.
const COMMIT_ATTEMPTS: u32 = 3;

/// Downloads `sources`, with everything in them, into the folder `target`.
///
/// Existing folders are merged; for an existing file the hooks are asked. Links and special files
/// are left out. An item that fails is named in the report and the job goes on; nothing is written
/// unless the whole job is within the limits of the client.
///
/// Dropping the future removes the temporary file.
pub async fn download<H: JobHooks>(
    client: &SftpClient,
    sources: &[RemotePath],
    target: &Path,
    hooks: &H,
) -> Outcome {
    let mut report = Report::default();
    let result = run(client, sources, target, hooks, &mut report).await;
    Outcome::new(result, report)
}

async fn run<H: JobHooks>(
    client: &SftpClient,
    sources: &[RemotePath],
    target: &Path,
    hooks: &H,
    report: &mut Report,
) -> Result<(), SftpError> {
    let walk = walk(client, sources, hooks, report).await?;
    let mut progress = Progress::default();
    for item in walk
        .items
        .iter()
        .filter(|item| item.kind == EntryKind::File)
    {
        progress.files_total += 1;
        progress.bytes_total = progress.bytes_total.saturating_add(item.size.unwrap_or(0));
    }
    // The user chose this folder, so a link that leads to it is followed here, once. Where that
    // fails, the checks below say why.
    let chosen = target.to_path_buf();
    let root = hooks
        .cancel()
        .stop(async { Ok(tokio::fs::canonicalize(&chosen).await) })
        .await?
        .unwrap_or(chosen);
    let mut job = Job {
        client,
        hooks,
        report,
        progress,
        claims: NameClaims::new(Platform::current()),
        overwrites: Overwrites::default(),
        written: HashSet::new(),
        listings: Arc::default(),
        folders: HashMap::new(),
        root,
    };
    for (index, item) in walk.items.iter().enumerate() {
        if hooks.cancel().is_cancelled() {
            return Err(SftpError::Cancelled);
        }
        // Items are addressed by `u32`, as the walk sees to.
        job.item(&walk, index as u32, item).await?;
    }
    hooks.progress(&job.progress);
    Ok(())
}

/// Why an item ends early.
enum Stop {
    /// The whole job ends: cancelled, or the channel is gone.
    Job(SftpError),
    /// Only this item fails, with this sentence.
    Item(String),
}

impl From<SftpError> for Stop {
    fn from(error: SftpError) -> Self {
        if error.is_lost() || error == SftpError::Cancelled {
            Self::Job(error)
        } else {
            Self::Item(error.to_string())
        }
    }
}

impl From<Blocked> for Stop {
    fn from(blocked: Blocked) -> Self {
        Self::Item(blocked.to_string())
    }
}

fn unwritten(error: io::Error) -> Stop {
    Blocked::Io(error).into()
}

/// What goes to a local name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    File,
    Folder,
}

/// Why an item gets another name than the one the server's name stands for.
#[derive(Debug, Clone, Copy)]
enum Renamed {
    /// The name leads to something this job wrote.
    Own,
    /// The name is only another name for something that is there.
    Alias,
}

/// Where an item goes.
struct Place {
    path: PathBuf,
    /// For a folder: the one to merge into, if there is one.
    approval: Approval,
}

/// The local name of one item while its place is looked for.
struct Name {
    /// The name the server's name stands for here.
    local: Vec<u8>,
    /// The name it gets: `local`, or that with a number.
    given: Vec<u8>,
    renamed: Option<Renamed>,
}

/// One download.
struct Job<'a, H> {
    client: &'a SftpClient,
    hooks: &'a H,
    report: &'a mut Report,
    progress: Progress,
    claims: NameClaims,
    overwrites: Overwrites,
    /// The files this job wrote and the folders it used: none of them is written to again.
    written: HashSet<Identity>,
    listings: Arc<Mutex<Listings>>,
    /// The local folder of every folder item that got one.
    folders: HashMap<u32, PathBuf>,
    /// The chosen folder.
    root: PathBuf,
}

impl<'a, H: JobHooks> Job<'a, H> {
    /// Handles one item. An error ends the job.
    async fn item(&mut self, walk: &Walk, index: u32, item: &Item) -> Result<(), SftpError> {
        // A selected entry goes into the chosen folder. What is in a folder that was not made, or
        // not merged into, is left out; that folder has its report line.
        let (claim, folder) = match item.parent {
            None => (0, self.root.clone()),
            Some(parent) => match self.folders.get(&parent) {
                Some(folder) => (parent + 1, folder.clone()),
                None => return Ok(()),
            },
        };
        let remote = walk.path(index)?;
        let done = match item.kind {
            EntryKind::Link => Err(Stop::Item(
                "Not downloaded, links are not followed.".to_owned(),
            )),
            EntryKind::Other => Err(Stop::Item(
                "Not downloaded, it is not a file or folder.".to_owned(),
            )),
            EntryKind::Folder => self.folder(index, item, claim, &folder, &remote).await,
            EntryKind::File => self.file(item, claim, &folder, &remote).await,
        };
        match done {
            Ok(()) => Ok(()),
            Err(Stop::Job(error)) => Err(error),
            Err(Stop::Item(sentence)) => {
                self.tell(&remote, &sentence);
                Ok(())
            }
        }
    }

    fn tell(&mut self, remote: &RemotePath, sentence: &str) {
        let remote = shown(remote.as_bytes());
        self.report.push(format!("{remote}: {sentence}"));
    }

    /// The local name for `item`, claimed in the folder `claim` stands for.
    fn name(&mut self, claim: u32, item: &Item) -> Result<Name, Stop> {
        let local = local_name(&item.name, Platform::current()).map_err(|refusal| {
            Stop::Item(match refusal {
                NameRefusal::Invalid => "Not downloaded, this name cannot be used here.".to_owned(),
                NameRefusal::TooLong => {
                    "Not downloaded, the name is too long for this device.".to_owned()
                }
            })
        })?;
        let given = self.claims.claim(claim, local.bytes.clone());
        Ok(Name {
            local: local.bytes,
            given,
            renamed: None,
        })
    }

    /// Says under which name an item was saved, if that is not its name on the server.
    fn tell_name(&mut self, item: &Item, remote: &RemotePath, name: &Name) {
        if name.given.as_slice() == &item.name[..] {
            return;
        }
        let why = match name.renamed {
            Some(Renamed::Own) => "this job already wrote something under that name",
            Some(Renamed::Alias) => {
                "the name stands for another file or folder here, which was left as it is"
            }
            None if name.given != name.local => "another item has the same name",
            None => "the name cannot be used as it is on this device",
        };
        let given = shown(&name.given);
        self.tell(remote, &format!("saved as \"{given}\", because {why}."));
    }

    /// Runs `work`, which blocks, off the async threads. What it returns after the job was
    /// cancelled or dropped is dropped.
    async fn blocking<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, Stop> {
        let done = self
            .hooks
            .cancel()
            .stop(async { Ok(tokio::task::spawn_blocking(work).await) })
            .await?;
        done.map_err(|_| Stop::Item("It could not be written.".to_owned()))
    }

    /// What is in `folder` under `name`, and whether that name is only another one for it.
    async fn examine(&self, folder: &Path, name: &[u8]) -> Result<(PathBuf, Found, bool), Stop> {
        let path = child(folder, name).ok_or_else(|| {
            Stop::Item("Not downloaded, this name cannot be used here.".to_owned())
        })?;
        let (root, folder, name) = (self.root.clone(), folder.to_path_buf(), name.to_vec());
        let listings = self.listings.clone();
        self.blocking(move || {
            check_folders(&root, &folder)?;
            let found = look(&path).map_err(Blocked::Io)?;
            let alias = matches!(found, Found::File(_) | Found::Folder(_))
                && listings
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .is_alias(&folder, &name)
                    .map_err(Blocked::Io)?;
            Ok::<_, Blocked>((path, found, alias))
        })
        .await?
        .map_err(Stop::from)
    }

    /// The next numbered form of `local` under which nothing is in `folder`.
    async fn free_name(
        &mut self,
        claim: u32,
        folder: &Path,
        local: &[u8],
    ) -> Result<Vec<u8>, Stop> {
        for _ in 0..NUMBER_ATTEMPTS {
            let numbered = self.claims.claim(claim, local.to_vec());
            if self.examine(folder, &numbered).await?.1 == Found::Nothing {
                return Ok(numbered);
            }
        }
        Err(Stop::Item("No free name was found for it.".to_owned()))
    }

    /// Where `name` goes in `folder`, asking about a file that is there; `None` when the user
    /// wants that file kept.
    async fn place(
        &mut self,
        claim: u32,
        folder: &Path,
        name: &mut Name,
        kind: Kind,
    ) -> Result<Option<Place>, Stop> {
        let (path, found, alias) = self.examine(folder, &name.given).await?;
        let approval = match found {
            Found::Nothing => Approval::New,
            Found::Link => return Err(Blocked::Link.into()),
            Found::Special => {
                return Err(Stop::Item(
                    "Something that is not a file or folder is in the way.".to_owned(),
                ));
            }
            Found::File(identity) | Found::Folder(identity)
                if alias || self.written.contains(&identity) =>
            {
                name.renamed = Some(if self.written.contains(&identity) {
                    Renamed::Own
                } else {
                    Renamed::Alias
                });
                name.given = self.free_name(claim, folder, &name.local).await?;
                let path = child(folder, &name.given).ok_or(Blocked::NotAFolder)?;
                return Ok(Some(Place {
                    path,
                    approval: Approval::New,
                }));
            }
            Found::File(identity) if kind == Kind::File => {
                let question = OverwriteQuestion {
                    name: display_name(&name.given),
                    link_target: false,
                };
                if !self.overwrites.replace(self.hooks, question).await? {
                    return Ok(None);
                }
                Approval::Replace(identity)
            }
            Found::Folder(identity) if kind == Kind::Folder => Approval::Replace(identity),
            Found::File(_) => {
                return Err(Stop::Item(
                    "Not downloaded, a file is in the way of this folder.".to_owned(),
                ));
            }
            Found::Folder(_) => {
                return Err(Stop::Item(
                    "Not downloaded, a folder is in the way of this file.".to_owned(),
                ));
            }
        };
        Ok(Some(Place { path, approval }))
    }

    /// Makes the local folder of a folder item, or takes the one that is there.
    async fn folder(
        &mut self,
        index: u32,
        item: &Item,
        claim: u32,
        folder: &Path,
        remote: &RemotePath,
    ) -> Result<(), Stop> {
        let mut name = self.name(claim, item)?;
        self.progress.current = display_name(&item.name);
        self.hooks.progress(&self.progress);
        for _ in 0..COMMIT_ATTEMPTS {
            let Some(place) = self.place(claim, folder, &mut name, Kind::Folder).await? else {
                break;
            };
            let identity = match place.approval {
                Approval::Replace(identity) => identity,
                Approval::New => {
                    let (root, parent) = (self.root.clone(), folder.to_path_buf());
                    let path = place.path.clone();
                    let made = self
                        .blocking(move || {
                            check_folders(&root, &parent)?;
                            match std::fs::create_dir(&path) {
                                Ok(()) => look(&path).map(Some),
                                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                                    Ok(None)
                                }
                                Err(error) => Err(error),
                            }
                            .map_err(Blocked::Io)
                        })
                        .await??;
                    match made {
                        Some(Found::Folder(identity)) => identity,
                        // Something appeared meanwhile: look again.
                        _ => continue,
                    }
                }
            };
            self.written.insert(identity);
            self.folders.insert(index, place.path);
            self.tell_name(item, remote, &name);
            return Ok(());
        }
        Err(Stop::Item(
            "Not downloaded, the target kept changing.".to_owned(),
        ))
    }

    /// Downloads one file.
    async fn file(
        &mut self,
        item: &Item,
        claim: u32,
        folder: &Path,
        remote: &RemotePath,
    ) -> Result<(), Stop> {
        let mut name = self.name(claim, item)?;
        self.progress.current = display_name(&item.name);
        self.hooks.progress(&self.progress);
        let announced = self.announced(item, remote).await?;

        // Ask before the transfer: a file that is to be kept costs nothing.
        let Some(mut place) = self.place(claim, folder, &mut name, Kind::File).await? else {
            return Err(skipped());
        };
        let handle = self
            .hooks
            .cancel()
            .stop(self.client.open_file(remote))
            .await?;
        let (root, parent) = (self.root.clone(), folder.to_path_buf());
        let wanted = name.given.clone();
        let (mut temp, file) = self
            .blocking(move || {
                // Again: the question and the server took their time.
                check_folders(&root, &parent)?;
                create_temp(&parent, &wanted).map_err(Blocked::Io)
            })
            .await??;
        // Declared after `temp`, so it is closed before the temporary file is removed.
        let mut file = tokio::fs::File::from_std(file);
        self.transfer(&handle, &mut file, announced).await?;
        drop(handle);
        drop(file.into_std().await);

        for attempt in 1..=COMMIT_ATTEMPTS {
            if self.hooks.cancel().is_cancelled() {
                return Err(SftpError::Cancelled.into());
            }
            match self.commit(temp, &place).await? {
                Committed::Done {
                    identity,
                    left_over,
                } => {
                    self.written.insert(identity);
                    self.progress.files_done += 1;
                    self.hooks.progress(&self.progress);
                    self.tell_name(item, remote, &name);
                    if let Some(left_over) = left_over {
                        let left_over = shown(left_over.to_string_lossy().as_bytes());
                        self.tell(
                            remote,
                            &format!(
                                "saved, but the temporary file \"{left_over}\" could not be \
                                 removed."
                            ),
                        );
                    }
                    return Ok(());
                }
                Committed::Changed(back) => temp = back,
            }
            // Something else is there now: decide again, which may ask. Not after the last try,
            // whose answer could not count.
            if attempt < COMMIT_ATTEMPTS {
                place = match self.place(claim, folder, &mut name, Kind::File).await? {
                    Some(place) => place,
                    None => return Err(skipped()),
                };
            }
        }
        Err(Stop::Item(
            "Not downloaded, the target kept changing.".to_owned(),
        ))
    }

    /// The size the server announces for a file, asked just before it is read. The same reply
    /// tells whether it still is a file: a listing may describe a link by what it points to.
    async fn announced(&mut self, item: &Item, remote: &RemotePath) -> Result<Option<u64>, Stop> {
        let stat = self.hooks.cancel().stop(self.client.lstat(remote)).await?;
        let stat = stat.ok_or(SftpError::NotFound)?;
        // Without permissions the reply says nothing about the type.
        if stat.permissions.is_some() && stat.kind != EntryKind::File {
            return Err(Stop::Item(match stat.kind {
                EntryKind::Link => "Not downloaded, links are not followed.".to_owned(),
                _ => "Not downloaded, it is not a file any more.".to_owned(),
            }));
        }
        let listed = item.size.unwrap_or(0);
        let size = stat.size.or(item.size);
        self.progress.bytes_total = self
            .progress
            .bytes_total
            .saturating_sub(listed)
            .saturating_add(size.unwrap_or(0));
        Ok(size)
    }

    /// Reads the open remote file into `file`, several requests at a time, and has it on the disk
    /// at the end. The server is held to its announcement: not much more, not less.
    async fn transfer(
        &mut self,
        handle: &OpenHandle,
        file: &mut tokio::fs::File,
        announced: Option<u64>,
    ) -> Result<(), Stop> {
        let (client, hooks) = (self.client, self.hooks);
        let cancel = hooks.cancel();
        let most = announced.unwrap_or(0).saturating_add(MAX_ABOVE_ANNOUNCED);
        let expected = announced.unwrap_or(u64::MAX);
        let read = |offset: u64, len: u32| client.read_at(handle, offset, len);
        // Keyed by offset and length of the request. The first one is always where the file ends
        // so far.
        let mut window = Window::new();
        let mut next = 0_u64;
        let mut written = 0_u64;
        loop {
            // Up to the announced end and one request there; beyond it one at a time.
            while window.len() < REQUESTS_IN_FLIGHT && (window.len() == 0 || next <= expected) {
                window.push_back((next, CHUNK_LEN), read(next, CHUNK_LEN));
                next = next.saturating_add(u64::from(CHUNK_LEN));
            }
            let reply = cancel.stop(async { Ok(window.next().await) }).await?;
            let Some(((offset, len), reply)) = reply else {
                break;
            };
            let Some(data) = reply? else {
                break;
            };
            if data.is_empty() {
                return Err(Stop::Item(
                    "Not downloaded, the server sent an empty reply.".to_owned(),
                ));
            }
            // At most a packet, so this fits.
            let got = data.len() as u64;
            if got > u64::from(len) {
                return Err(Stop::Item(
                    "Not downloaded, the server sent more data than was asked for.".to_owned(),
                ));
            }
            written = written.saturating_add(got);
            if written > most {
                return Err(Stop::Item(
                    "Not downloaded, the server sent far more than the file's announced size."
                        .to_owned(),
                ));
            }
            cancel
                .stop(async { Ok(file.write_all(&data).await) })
                .await?
                .map_err(unwritten)?;
            if got < u64::from(len) {
                // The rest of this request comes before anything that follows it.
                let (offset, len) = (offset + got, len - got as u32);
                window.push_front((offset, len), read(offset, len));
            }
            self.progress.bytes_done = self.progress.bytes_done.saturating_add(got);
            self.progress.bytes_total = self.progress.bytes_total.max(self.progress.bytes_done);
            hooks.progress(&self.progress);
        }
        if announced.is_some_and(|size| written < size) {
            return Err(Stop::Item(
                "Not downloaded, the file changed or the server stopped early.".to_owned(),
            ));
        }
        // A write error shows at the flush at the earliest; some volumes only report one when the
        // data goes to the disk, and the file must not get its name then.
        cancel
            .stop(async {
                Ok(match file.flush().await {
                    Ok(()) => file.sync_all().await,
                    Err(error) => Err(error),
                })
            })
            .await?
            .map_err(unwritten)?;
        Ok(())
    }

    /// Gives the temporary file its name. Once started this is waited for, also by a cancelled
    /// job, so that the report and the disk agree.
    async fn commit(&self, temp: TempFile, place: &Place) -> Result<Committed, Stop> {
        let (root, path) = (self.root.clone(), place.path.clone());
        let approval = place.approval.clone();
        tokio::task::spawn_blocking(move || commit(&root, temp, &path, &approval))
            .await
            .map_err(|_| Stop::Item("It could not be written.".to_owned()))?
            .map_err(Stop::from)
    }
}

fn skipped() -> Stop {
    Stop::Item("Skipped, the file that is there was kept.".to_owned())
}
