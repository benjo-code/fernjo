//! Errors of the file access. The server's error texts are never kept or shown.

use russh_sftp::client::error::Error as ReplyError;
use russh_sftp::protocol::StatusCode;

/// Failure of an SFTP operation. `Display` output is a fixed sentence per variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SftpError {
    #[error("This server does not offer file access (SFTP).")]
    Unavailable,
    #[error("The file connection to the server was lost; try again to open a new one.")]
    Lost,
    #[error("The server did not answer in time; try again to open a new file connection.")]
    TimedOut,
    #[error("The session has ended; reconnect the tab to work with files again.")]
    SessionEnded,
    #[error("The file or folder is not there any more; refresh the folder.")]
    NotFound,
    #[error("The server does not allow this; check your permissions on the server.")]
    PermissionDenied,
    #[error("A file or folder with this name already exists; choose another name.")]
    NameExists,
    #[error(
        "This name cannot be used; take 1 to 255 bytes without \"/\", and not \".\" or \"..\"."
    )]
    InvalidName,
    #[error(
        "This path cannot be used; enter a path of at most 4096 bytes without a NUL character."
    )]
    InvalidPath,
    #[error("This is not a folder, so it cannot be opened.")]
    NotAFolder,
    #[error("The server refused the request; check the item and your permissions on the server.")]
    Refused,
    #[error("The folder could not be read completely; try again.")]
    ListingFailed,
    #[error("This is too much for one job; select less and try again.")]
    JobTooLarge,
    #[error("The action was cancelled.")]
    Cancelled,
}

impl SftpError {
    /// Stable machine-readable code for the UI.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Unavailable => "sftp_unavailable",
            Self::Lost => "sftp_lost",
            Self::TimedOut => "sftp_timeout",
            Self::SessionEnded => "sftp_session_ended",
            Self::NotFound => "remote_not_found",
            Self::PermissionDenied => "remote_permission_denied",
            Self::NameExists => "name_exists",
            Self::InvalidName => "invalid_name",
            Self::InvalidPath => "invalid_path",
            Self::NotAFolder => "remote_not_a_folder",
            Self::Refused => "remote_refused",
            Self::ListingFailed => "listing_failed",
            Self::JobTooLarge => "job_too_large",
            Self::Cancelled => "cancelled",
        }
    }

    /// True when the SFTP channel is gone: the client cannot be used any more.
    pub fn is_lost(&self) -> bool {
        matches!(self, Self::Lost | Self::TimedOut | Self::SessionEnded)
    }

    /// What a failed request of `russh-sftp` means. Whatever it cannot explain (a broken packet,
    /// a reply of the wrong kind, a stopped task) counts as a lost channel.
    pub(crate) fn from_reply(error: ReplyError) -> Self {
        match error {
            ReplyError::Status(status) => match status.status_code {
                StatusCode::NoSuchFile => Self::NotFound,
                StatusCode::PermissionDenied => Self::PermissionDenied,
                StatusCode::ConnectionLost | StatusCode::NoConnection => Self::Lost,
                _ => Self::Refused,
            },
            ReplyError::Timeout => Self::TimedOut,
            ReplyError::Limited(_) => Self::Refused,
            ReplyError::IO(_)
            | ReplyError::UnexpectedPacket
            | ReplyError::UnexpectedBehavior(_) => Self::Lost,
        }
    }
}

#[cfg(test)]
mod tests {
    use russh_sftp::protocol::Status;

    use super::*;

    const ALL: [SftpError; 14] = [
        SftpError::Unavailable,
        SftpError::Lost,
        SftpError::TimedOut,
        SftpError::SessionEnded,
        SftpError::NotFound,
        SftpError::PermissionDenied,
        SftpError::NameExists,
        SftpError::InvalidName,
        SftpError::InvalidPath,
        SftpError::NotAFolder,
        SftpError::Refused,
        SftpError::ListingFailed,
        SftpError::JobTooLarge,
        SftpError::Cancelled,
    ];

    #[test]
    fn codes_are_stable_and_every_error_is_a_sentence() {
        let codes = ALL.map(|e| e.code());
        assert_eq!(
            codes,
            [
                "sftp_unavailable",
                "sftp_lost",
                "sftp_timeout",
                "sftp_session_ended",
                "remote_not_found",
                "remote_permission_denied",
                "name_exists",
                "invalid_name",
                "invalid_path",
                "remote_not_a_folder",
                "remote_refused",
                "listing_failed",
                "job_too_large",
                "cancelled",
            ]
        );
        assert_eq!(
            SftpError::Unavailable.to_string(),
            "This server does not offer file access (SFTP)."
        );
        for error in ALL {
            let text = error.to_string();
            assert!(text.ends_with('.'), "{text}");
        }
        let lost: Vec<_> = ALL.into_iter().filter(SftpError::is_lost).collect();
        assert_eq!(
            lost,
            [
                SftpError::Lost,
                SftpError::TimedOut,
                SftpError::SessionEnded
            ]
        );
    }

    #[test]
    fn failed_requests_map_to_errors() {
        let status = |status_code| {
            ReplyError::Status(Status {
                id: 1,
                status_code,
                error_message: "SENTINEL".to_owned(),
                language_tag: "en-US".to_owned(),
            })
        };
        let text = || "SENTINEL".to_owned();
        for (reply, expected) in [
            (status(StatusCode::NoSuchFile), SftpError::NotFound),
            (
                status(StatusCode::PermissionDenied),
                SftpError::PermissionDenied,
            ),
            (status(StatusCode::ConnectionLost), SftpError::Lost),
            (status(StatusCode::NoConnection), SftpError::Lost),
            (status(StatusCode::Ok), SftpError::Refused),
            (status(StatusCode::Eof), SftpError::Refused),
            (status(StatusCode::Failure), SftpError::Refused),
            (status(StatusCode::BadMessage), SftpError::Refused),
            (status(StatusCode::OpUnsupported), SftpError::Refused),
            (ReplyError::Timeout, SftpError::TimedOut),
            (ReplyError::Limited(text()), SftpError::Refused),
            (ReplyError::IO(text()), SftpError::Lost),
            (ReplyError::UnexpectedPacket, SftpError::Lost),
            (ReplyError::UnexpectedBehavior(text()), SftpError::Lost),
        ] {
            let error = SftpError::from_reply(reply);
            assert_eq!(error, expected);
            assert!(!error.to_string().contains("SENTINEL"));
        }
    }
}
