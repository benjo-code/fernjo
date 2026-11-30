//! SFTP file access on a second channel of an SSH connection (Milestone 16).
//!
//! The server is untrusted: `russh-sftp` speaks the protocol (only its `RawSftpSession`, which
//! refuses a packet above 256 KiB before allocating it), while the limits of a listing, the
//! handling of paths and names and the end of a lost channel are fernjo's own.

mod channel;
mod client;
mod delete;
mod download;
mod error;
mod job;
mod local;
mod path;
mod sever;
mod source;
mod target;
mod upload;
mod walk;
mod window;

use std::time::Duration;

pub use channel::SftpOpener;
pub(crate) use channel::{OpenRequests, requests, serve};
pub use client::{Entry, EntryKind, Listing, SftpClient, Stat};
pub use delete::delete;
pub use download::download;
pub use error::SftpError;
pub use job::{
    Cancel, Ending, JobHooks, MAX_REPORT_LINES, Outcome, Overwrite, OverwriteQuestion, Progress,
    Report,
};
pub use local::{LocalName, NameClaims, NameRefusal, Platform, local_name, temp_name};
pub use path::{RemotePath, check_new_name, display_name};
pub use upload::upload;

/// Largest SFTP packet taken from a server.
const MAX_PACKET_LEN: u32 = 256 * 1024;
/// Longest handle a server may give; the protocol's own limit.
const MAX_HANDLE_LEN: usize = 256;
/// Most requests that wait to be written to the stream, whole or in part. Replies are what paces
/// the requests, and a server may answer what it never read; an honest one leaves at most the
/// requests under way, far fewer. A request is at most about 33 KiB.
const MAX_UNSENT_REQUESTS: usize = 512;
/// Longest remote path, in bytes.
const MAX_PATH_LEN: usize = 4096;
/// Longest new name, in bytes.
const MAX_NEW_NAME_LEN: usize = 255;
/// Longest name of a temporary file of a transfer, in bytes.
const MAX_TEMP_NAME_LEN: usize = 255;
/// Longest local name: bytes, on Windows UTF-16 units.
const MAX_LOCAL_NAME_LEN: usize = 255;
/// Longest name taken from a listing, in bytes.
const MAX_NAME_LEN: usize = 1024;
/// Most entries of one listing.
const MAX_LISTING_ENTRIES: usize = 10_000;
/// Most name bytes of one listing.
const MAX_LISTING_NAME_BYTES: usize = 4 * 1024 * 1024;
/// Replies without an entry, in a row, that end a listing with an error.
const MAX_EMPTY_REPLIES: u32 = 100;
/// Bytes of a file that one request asks for or carries.
const CHUNK_LEN: u32 = 32 * 1024;
/// Requests of one file that are under way at once.
const REQUESTS_IN_FLIGHT: usize = 16;
/// Most bytes a download takes above the size the server announced; without a size, in all.
const MAX_ABOVE_ANNOUNCED: u64 = 64 * 1024 * 1024;

/// Timeouts and limits of an SFTP client.
#[derive(Debug, Clone, Copy)]
pub struct SftpOptions {
    /// Wait for the reply to one request, in whole seconds (rounded up). A timeout ends the client.
    pub request_timeout: Duration,
    /// Wait for the whole read of one folder for a listing.
    pub listing_timeout: Duration,
    /// Wait for `russh-sftp` to take data that arrived from the channel.
    pub delivery_timeout: Duration,
    /// Bounds of one job.
    pub limits: JobLimits,
}

impl Default for SftpOptions {
    fn default() -> Self {
        Self {
            request_timeout: Duration::from_secs(60),
            listing_timeout: Duration::from_secs(60),
            delivery_timeout: Duration::from_secs(5),
            limits: JobLimits::default(),
        }
    }
}

/// Bounds of the walk of one job (download, upload or delete).
#[derive(Debug, Clone, Copy)]
pub struct JobLimits {
    /// Files and folders.
    pub items: usize,
    /// Folder levels; a selected entry is level 1.
    pub depth: usize,
    /// All names together.
    pub name_bytes: usize,
}

impl Default for JobLimits {
    fn default() -> Self {
        Self {
            items: 100_000,
            depth: 64,
            name_bytes: 16 * 1024 * 1024,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Guards the `raw-string` feature of `russh-sftp`: without it this does not compile.
    #[test]
    fn remote_names_keep_their_bytes() {
        let name = russh_sftp::protocol::SftpString::from(b"a\xff".to_vec());
        assert_eq!(name.as_bytes(), b"a\xff");
    }

    #[test]
    fn default_options_are_the_documented_limits() {
        let options = SftpOptions::default();
        assert_eq!(options.request_timeout, Duration::from_secs(60));
        assert_eq!(options.listing_timeout, Duration::from_secs(60));
        assert_eq!(options.delivery_timeout, Duration::from_secs(5));
        assert_eq!(options.limits.items, 100_000);
        assert_eq!(options.limits.depth, 64);
        assert_eq!(options.limits.name_bytes, 16 * 1024 * 1024);
    }
}
