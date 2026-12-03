//! Writes a mRemoteNG export of a synthetic tree, with passwords, for the independent check in
//! `tools/mremoteng-vectors.cs`.
//!
//! `cargo run -p fernjo-import --example mremoteng_export_sample -- <dir>`, then
//! `dotnet run tools/mremoteng-vectors.cs -- check <dir>/sample.xml <dir>/sample.expected.json`
//!
//! `sample.expected.json` is built from the sample data below, not from the export plan. All its
//! passwords are made up and in clear.

use std::error::Error;
use std::path::PathBuf;
use std::process::ExitCode;

use fernjo_core::{CredentialId, Node, NodeId, NodeKind, Protocol, Settings, Tree};
use fernjo_import::mremoteng::export::{
    CredentialSecret, EXPORT_ITERATIONS, ExportCredential, ExportCredentials, plan,
};
use fernjo_import::mremoteng::write::write;
use secrecy::SecretString;
use serde_json::{Value, json};

/// Non-ASCII, within U+00FF: mRemoteNG takes one byte per character of a master password.
const MASTER: &str = "Master pässwörd §°ÿ <&>";

/// One node of the sample.
struct Sample {
    name: &'static str,
    /// `None` for a folder.
    protocol: Option<Protocol>,
    credential: Credential,
    children: Vec<Sample>,
}

/// The credential a sample node sets itself.
enum Credential {
    None,
    Password(&'static str),
    PrivateKey,
}

fn folder(name: &'static str, credential: Credential, children: Vec<Sample>) -> Sample {
    Sample {
        name,
        protocol: None,
        credential,
        children,
    }
}

fn connection(name: &'static str, protocol: Protocol, credential: Credential) -> Sample {
    Sample {
        name,
        protocol: Some(protocol),
        credential,
        children: Vec::new(),
    }
}

fn sample() -> Vec<Sample> {
    use Credential::{None, Password, PrivateKey};
    use Protocol::{Rdp, Ssh};
    vec![
        folder(
            "Servers",
            Password("synthetic-folder-password"),
            vec![
                connection("web1", Ssh, Password("p@ss <&> \"double\" 'single' \\ end")),
                connection("rdp <& \"quoted\"> 'x'", Rdp, None),
                folder(
                    "Nested ünï 世界",
                    None,
                    vec![
                        connection("db", Ssh, PrivateKey),
                        connection("win 🔐", Rdp, Password("Grüße, 世界 – 🔐 e\u{301} é")),
                        connection("spaces", Ssh, Password("  leading\tand trailing  ")),
                    ],
                ),
                folder("Empty & <folder>", None, Vec::new()),
            ],
        ),
        connection("jump", Ssh, Password("synthetic-jump-password")),
        connection("bare", Rdp, None),
    ]
}

/// The tree node of `sample`; adds its vault entry to `credentials` and its expected values, and
/// those of everything below it, to `expected` in tree order.
fn build(
    sample: &Sample,
    above: &str,
    credentials: &mut ExportCredentials,
    expected: &mut Vec<Value>,
) -> Node {
    let path = if above.is_empty() {
        sample.name.to_owned()
    } else {
        format!("{above} / {}", sample.name)
    };
    let (secret, password) = match sample.credential {
        Credential::None => (None, None),
        Credential::Password(p) => (
            Some(CredentialSecret::Password(SecretString::from(p.to_owned()))),
            Some(p),
        ),
        Credential::PrivateKey => (Some(CredentialSecret::PrivateKey), None),
    };
    let credential = secret.map(|secret| {
        let id = CredentialId::new_v4();
        let entry = ExportCredential {
            username: Some("sample-user".to_owned()),
            domain: None,
            secret,
        };
        credentials.insert(id, entry);
        id
    });
    expected.push(json!({ "path": path, "password": password }));

    let children = sample
        .children
        .iter()
        .map(|child| build(child, &path, credentials, expected))
        .collect();
    let kind = match sample.protocol {
        None => NodeKind::Folder { children },
        Some(protocol) => NodeKind::Connection {
            protocol,
            host: "host.example".to_owned(),
        },
    };
    Node {
        id: NodeId::new_v4(),
        name: sample.name.to_owned(),
        description: "line one\nline <two> & \"three\"".to_owned(),
        settings: Settings {
            credential,
            ..Settings::default()
        },
        kind,
    }
}

fn run(dir: PathBuf) -> Result<(), Box<dyn Error>> {
    let mut credentials = ExportCredentials::new();
    let mut expected = Vec::new();
    let nodes = sample()
        .iter()
        .map(|s| build(s, "", &mut credentials, &mut expected))
        .collect();
    let planned = plan(&Tree::from_children(nodes), None, Some(&credentials))?;
    let xml = write(&planned, Some(&SecretString::from(MASTER.to_owned())))?;
    let expected = json!({
        "password": MASTER,
        "iterations": EXPORT_ITERATIONS,
        "nodes": expected,
    });

    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("sample.xml"), xml)?;
    std::fs::write(
        dir.join("sample.expected.json"),
        serde_json::to_string_pretty(&expected)? + "\n",
    )?;
    println!(
        "wrote sample.xml and sample.expected.json to {}",
        dir.display()
    );
    Ok(())
}

fn main() -> ExitCode {
    let Some(dir) = std::env::args_os().nth(1).map(PathBuf::from) else {
        eprintln!("usage: mremoteng_export_sample <dir>");
        return ExitCode::from(2);
    };
    match run(dir) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
