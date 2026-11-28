//! SFTP file access on a second channel of an SSH connection (Milestone 16).

#[cfg(test)]
mod tests {
    #[test]
    fn remote_names_keep_their_bytes() {
        let name = russh_sftp::protocol::SftpString::from(b"a\xff".to_vec());
        assert_eq!(name.as_bytes(), b"a\xff");
    }
}
