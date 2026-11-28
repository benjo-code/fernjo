//! Builders shared by the tests of the mRemoteNG export. Each test binary uses its own part.
#![allow(dead_code)]

use fernjo_core::{CredentialId, Node, NodeId, NodeKind, Protocol, RdpResolution, Settings};
use fernjo_import::mremoteng::export::{
    CredentialSecret, ExportCredential, ExportCredentials, ExportNode,
};
use secrecy::{ExposeSecret, SecretString};

pub fn node(name: &str, settings: Settings, kind: NodeKind) -> Node {
    Node {
        id: NodeId::new_v4(),
        name: name.to_owned(),
        description: String::new(),
        settings,
        kind,
    }
}

pub fn folder(name: &str, settings: Settings, children: Vec<Node>) -> Node {
    node(name, settings, NodeKind::Folder { children })
}

pub fn connection(name: &str, protocol: Protocol, settings: Settings) -> Node {
    let host = "host.example".to_owned();
    node(name, settings, NodeKind::Connection { protocol, host })
}

pub fn ssh(name: &str, settings: Settings) -> Node {
    connection(name, Protocol::Ssh, settings)
}

pub fn rdp(name: &str, settings: Settings) -> Node {
    connection(name, Protocol::Rdp, settings)
}

pub fn none() -> Settings {
    Settings::default()
}

pub fn user(name: &str) -> Settings {
    Settings {
        username: Some(name.to_owned()),
        ..none()
    }
}

pub fn port(port: u16) -> Settings {
    Settings {
        port: Some(port),
        ..none()
    }
}

pub fn cred(id: CredentialId) -> Settings {
    Settings {
        credential: Some(id),
        ..none()
    }
}

pub fn size(width: u16, height: u16) -> Settings {
    Settings {
        rdp_resolution: Some(RdpResolution::Fixed { width, height }),
        ..none()
    }
}

pub fn password_entry(
    user: Option<&str>,
    domain: Option<&str>,
    password: &str,
) -> ExportCredential {
    ExportCredential {
        username: user.map(str::to_owned),
        domain: domain.map(str::to_owned),
        secret: CredentialSecret::Password(SecretString::from(password.to_owned())),
    }
}

pub fn key_entry(user: Option<&str>) -> ExportCredential {
    ExportCredential {
        username: user.map(str::to_owned),
        domain: Some("KEYDOMAIN".to_owned()),
        secret: CredentialSecret::PrivateKey,
    }
}

pub fn vault<const N: usize>(entries: [(CredentialId, ExportCredential); N]) -> ExportCredentials {
    entries.into_iter().collect()
}

pub fn id() -> CredentialId {
    CredentialId::new_v4()
}

pub fn password(n: &ExportNode) -> Option<&str> {
    n.password.as_ref().map(|p| p.expose_secret())
}

pub fn empty_here(what: &str) -> String {
    format!(
        "has no {what} here but its folder has one; fernjo would take the folder's value when importing it"
    )
}

/// Folders at levels `1..level` and a connection at `level`.
pub fn chain(level: usize) -> Node {
    let mut n = ssh("leaf", none());
    for _ in 1..level {
        n = folder("f", none(), vec![n]);
    }
    n
}
