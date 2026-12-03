//! `import(export(tree))`: every node reads back with the values fernjo would connect with.

mod export_support;

use std::collections::{BTreeSet, HashMap};

use export_support::*;
use fernjo_core::{
    CredentialId, Node, NodeKind, Protocol, RdpResolution, Settings, Tree, is_valid_domain, resolve,
};
use fernjo_import::mremoteng::export::{
    CredentialSecret, ExportCredentials, ExportPlan, MAX_EXPORT_DEPTH, MAX_EXPORT_PASSWORDS, plan,
};
use fernjo_import::mremoteng::write::write;
use fernjo_import::mremoteng::{ImportPlan, PlannedEntry, plan as import_plan, read};
use fernjo_import::report::ReportLine;
use fernjo_vault::Secret;
use secrecy::{ExposeSecret, SecretString};

const MASTER: &str = "correct horse battery";

/// A vault entry as far as connecting uses it. No password: a private key.
struct Login {
    username: Option<String>,
    domain: Option<String>,
    password: Option<String>,
}

type Logins = HashMap<CredentialId, Login>;

/// The vault of the exported tree.
fn source_logins(credentials: &ExportCredentials) -> Logins {
    credentials
        .iter()
        .map(|(id, c)| {
            let password = match &c.secret {
                CredentialSecret::Password(p) => Some(p.expose_secret().to_owned()),
                CredentialSecret::PrivateKey => None,
            };
            let login = Login {
                username: c.username.clone(),
                domain: c.domain.clone(),
                password,
            };
            (*id, login)
        })
        .collect()
}

/// The vault entries an import creates.
fn imported_logins(entries: &[PlannedEntry]) -> Logins {
    entries
        .iter()
        .map(|e| {
            let Secret::Password { password } = &e.entry.secret else {
                panic!("the importer makes no keys");
            };
            let login = Login {
                username: e.entry.username.clone(),
                domain: e.entry.domain.clone(),
                password: Some(password.expose_secret().to_owned()),
            };
            (e.id, login)
        })
        .collect()
}

/// What a connection connects with.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Session {
    protocol: Protocol,
    host: String,
    port: u16,
    username: Option<String>,
    password: Option<String>,
    /// RDP only: domain, resolution, colour depth.
    display: Option<(Option<String>, RdpResolution, u8)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Row {
    /// The names from the top down to the node.
    path: Vec<String>,
    description: String,
    /// `None` for a folder.
    session: Option<Session>,
}

fn non_blank(value: Option<String>) -> Option<String> {
    value.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())
}

/// Every node in tree order with the values fernjo would connect with (the formulas of the
/// app's `connect_plan.rs`).
fn effective(top: &[Node], logins: &Logins) -> Vec<Row> {
    fn walk<'a>(
        nodes: &'a [Node],
        ancestors: &mut Vec<&'a Node>,
        logins: &Logins,
        out: &mut Vec<Row>,
    ) {
        for node in nodes {
            let path = ancestors
                .iter()
                .map(|a| a.name.clone())
                .chain([node.name.clone()])
                .collect();
            let session = match &node.kind {
                NodeKind::Folder { .. } => None,
                NodeKind::Connection { protocol, host } => {
                    let r = resolve(ancestors, node);
                    let rdp = *protocol == Protocol::Rdp;
                    // RDP takes nothing from an entry that is not a password
                    let login = r
                        .credential
                        .effective
                        .and_then(|id| logins.get(&id))
                        .filter(|l| !rdp || l.password.is_some());
                    let username = non_blank(r.username.effective)
                        .or_else(|| non_blank(login.and_then(|l| l.username.clone())));
                    let domain = non_blank(login.and_then(|l| l.domain.clone()))
                        .filter(|d| is_valid_domain(d))
                        .or_else(|| non_blank(r.domain.effective));
                    Some(Session {
                        protocol: *protocol,
                        host: host.trim().to_owned(),
                        port: r.port.effective.unwrap(),
                        username,
                        password: login
                            .and_then(|l| l.password.clone())
                            .filter(|p| !p.is_empty()),
                        display: rdp.then(|| {
                            (
                                domain,
                                r.rdp_resolution.effective.unwrap(),
                                r.rdp_color_depth.effective.unwrap(),
                            )
                        }),
                    })
                }
            };
            out.push(Row {
                path,
                description: node.description.clone(),
                session,
            });
            if let NodeKind::Folder { children } = &node.kind {
                ancestors.push(node);
                walk(children, ancestors, logins, out);
                ancestors.pop();
            }
        }
    }
    let mut out = Vec::new();
    walk(top, &mut Vec::new(), logins, &mut out);
    out
}

struct RoundTrip {
    export: ExportPlan,
    import: ImportPlan,
}

impl RoundTrip {
    /// The imported top nodes.
    fn nodes(&self) -> &[Node] {
        let NodeKind::Folder { children } = &self.import.folder.kind else {
            panic!("the import is a folder");
        };
        children
    }

    fn rows(&self) -> Vec<Row> {
        effective(self.nodes(), &imported_logins(&self.import.entries))
    }
}

/// Export, write, read and map. With `credentials`, under `master`.
fn round_trip_with(
    tree: &Tree,
    folder: Option<&Node>,
    credentials: Option<&ExportCredentials>,
    master: &str,
) -> RoundTrip {
    let export = plan(tree, folder.map(|f| f.id), credentials).unwrap();
    let master = credentials.map(|_| SecretString::from(master.to_owned()));
    let bytes = write(&export, master.as_ref()).unwrap();
    let document = read(&bytes, master.as_ref()).unwrap();
    let import = import_plan(&document, "2026-11-28", &[]);
    assert!(import.report.skipped.is_empty());
    RoundTrip { export, import }
}

fn round_trip(tree: &Tree, credentials: Option<&ExportCredentials>) -> RoundTrip {
    round_trip_with(tree, None, credentials, MASTER)
}

/// The tree reads back with the same values and the export has nothing to warn about. Returns the
/// round trip.
fn assert_round_trips(tree: &Tree, credentials: Option<&ExportCredentials>) -> RoundTrip {
    let logins = credentials.map(source_logins).unwrap_or_default();
    let back = round_trip(tree, credentials);
    assert_eq!(back.rows(), effective(tree.children(), &logins));
    assert_eq!(back.export.report.problems, Vec::<ReportLine>::new());
    back
}

fn described(mut node: Node, description: &str) -> Node {
    node.description = description.to_owned();
    node
}

fn hosted(mut node: Node, name: &str) -> Node {
    if let NodeKind::Connection { host, .. } = &mut node.kind {
        *host = name.to_owned();
    }
    node
}

/// What XML does not allow, and control characters it would allow but fernjo never writes.
const UNWRITABLE: [char; 6] = ['\0', '\u{1}', '\u{1B}', '\u{9F}', '\u{FFFE}', '\u{FFFF}'];

#[test]
fn unwritable_characters_never_reach_the_file_and_are_reported() {
    // what a synced or hand-edited tree could hold: all of them inside every text value
    let hostile = |clean: &str| {
        let (head, tail) = clean.split_at(2);
        format!("{head}{}{tail}", String::from_iter(UNWRITABLE))
    };
    let mut settings = user(&hostile("admin"));
    settings.domain = Some(hostile("CORP"));
    let mut node = rdp(&hostile("server"), settings);
    node.description = hostile("two\r\n\tlines");
    node.kind = NodeKind::Connection {
        protocol: Protocol::Rdp,
        host: hostile("host.example"),
    };
    let export = plan(&Tree::from_children(vec![node]), None, None).unwrap();
    let bytes = write(&export, None).unwrap();

    // a strict parser takes the file, and it holds none of them
    let text = std::str::from_utf8(&bytes).unwrap();
    roxmltree::Document::parse(text).unwrap();
    assert!(!text.chars().any(|c| UNWRITABLE.contains(&c)));

    let document = read(&bytes, None).unwrap();
    let import = import_plan(&document, "2026-11-28", &[]);
    assert!(import.report.skipped.is_empty());
    let NodeKind::Folder { children } = &import.folder.kind else {
        panic!("the import is a folder");
    };
    let back = &children[0];
    assert_eq!(back.name, "server");
    assert_eq!(back.description, "two\r\n\tlines");
    assert_eq!(back.settings.username.as_deref(), Some("admin"));
    assert_eq!(back.settings.domain.as_deref(), Some("CORP"));
    assert!(matches!(&back.kind, NodeKind::Connection { host, .. } if host == "host.example"));

    let lines: Vec<(&str, &str)> = export
        .report
        .problems
        .iter()
        .map(|l| (l.path.as_str(), l.text.as_str()))
        .collect();
    let expected: Vec<String> = ["name", "description", "host", "username", "domain"]
        .into_iter()
        .map(|field| format!("characters that cannot be written were removed from its {field}"))
        .collect();
    let expected: Vec<(&str, &str)> = expected.iter().map(|t| ("server", t.as_str())).collect();
    assert_eq!(lines, expected);
}

/// Three folder levels with settings at each, SSH and RDP, and local overrides.
fn nested() -> (Tree, ExportCredentials) {
    let [outer, inner, own, bare_domain] = std::array::from_fn(|_| id());
    let creds = vault([
        (
            outer,
            password_entry(Some("outer-user"), Some("CORP"), "outer-pw"),
        ),
        (
            inner,
            password_entry(Some("inner-user"), Some("INNER"), "inner-pw"),
        ),
        (own, password_entry(None, Some("OWN"), "own & <pw> \" ' \t")),
        (
            bare_domain,
            password_entry(Some("outer-user"), Some("CORP"), "other-pw"),
        ),
    ]);
    let top = Settings {
        domain: Some("TREE".to_owned()),
        rdp_color_depth: Some(16),
        credential: Some(outer),
        ..size(1920, 1080)
    };
    let middle = Settings {
        port: Some(2222),
        username: Some("middle".to_owned()),
        ..none()
    };
    let deep = Settings {
        credential: Some(inner),
        rdp_color_depth: Some(24),
        ..size(1280, 1024)
    };
    let override_all = Settings {
        username: Some("local".to_owned()),
        domain: Some("LOCAL".to_owned()),
        port: Some(4000),
        credential: Some(own),
        rdp_color_depth: Some(32),
        rdp_resolution: Some(RdpResolution::Fit),
        ..none()
    };
    let tree = Tree::from_children(vec![
        described(
            folder(
                "top",
                top,
                vec![
                    hosted(ssh("top-ssh", none()), "10.0.0.1"),
                    rdp("top-rdp", none()),
                    folder(
                        "middle",
                        middle,
                        vec![
                            ssh("middle-ssh", none()),
                            rdp("middle-rdp", port(3390)),
                            folder(
                                "deep",
                                deep,
                                vec![
                                    ssh("deep-ssh", user("dba")),
                                    rdp("deep-rdp", none()),
                                    rdp("override-rdp", override_all.clone()),
                                    ssh("override-ssh", override_all),
                                    // a tree domain below a credential with one: the
                                    // credential's wins before and after
                                    rdp(
                                        "tree-domain",
                                        Settings {
                                            domain: Some("IGNORED".to_owned()),
                                            ..none()
                                        },
                                    ),
                                    described(
                                        rdp("shared", cred(bare_domain)),
                                        "line one\r\nline two\n\tindented",
                                    ),
                                ],
                            ),
                        ],
                    ),
                ],
            ),
            "the top folder",
        ),
        folder(
            "plain",
            none(),
            vec![ssh("a", none()), ssh("b", port(22)), rdp("c", none())],
        ),
        described(ssh("alone", none()), "at the top"),
        rdp("alone-rdp", size(800, 600)),
    ]);
    (tree, creds)
}

#[test]
fn nested_inheritance_round_trips_without_passwords() {
    let (tree, _) = nested();
    let back = assert_round_trips(&tree, None);
    assert!(back.import.entries.is_empty());
}

#[test]
fn nested_inheritance_round_trips_with_passwords() {
    let (tree, creds) = nested();
    let back = assert_round_trips(&tree, Some(&creds));
    assert_eq!(back.export.passwords, 5);
    assert!(!back.import.entries.is_empty());
    // inheritance is kept, not flattened: what inherits in the tree sets nothing after the import
    let NodeKind::Folder { children } = &back.nodes()[0].kind else {
        panic!("top is a folder");
    };
    // an SSH and an RDP connection share the folder, so the SSH port has to be written out (the
    // accepted case of the design: mRemoteNG cannot say "unset" there)
    assert_eq!(children[0].settings, port(22));
    assert_eq!(children[1].settings, Settings::default());
}

#[test]
fn a_chosen_folder_round_trips() {
    let [above, below] = std::array::from_fn(|_| id());
    let creds = vault([
        (above, password_entry(Some("au"), Some("CORP"), "above-pw")),
        (below, password_entry(Some("bu"), Some("BELOW"), "below-pw")),
    ]);
    let inherited = Settings {
        username: Some("ops".to_owned()),
        port: Some(2200),
        credential: Some(above),
        rdp_color_depth: Some(24),
        ..size(1920, 1080)
    };
    let chosen = folder(
        "chosen",
        none(),
        vec![
            ssh("s", none()),
            rdp("r", none()),
            folder("sub", cred(below), vec![rdp("deep", none())]),
        ],
    );
    let tree = Tree::from_children(vec![
        folder("outer", inherited, vec![chosen.clone()]),
        ssh("elsewhere", none()),
    ]);
    for credentials in [Some(&creds), None] {
        let logins = credentials.map(source_logins).unwrap_or_default();
        let inside: Vec<Row> = effective(tree.children(), &logins)
            .into_iter()
            .filter(|r| r.path.len() > 1 && r.path[1] == "chosen")
            .map(|mut r| {
                r.path.remove(0);
                r
            })
            .collect();
        assert_eq!(inside.len(), 5);
        let back = round_trip_with(&tree, Some(&chosen), credentials, MASTER);
        assert_eq!(back.rows(), inside);
        assert!(back.export.report.problems.is_empty());
    }
}

#[test]
fn level_59_round_trips() {
    assert_eq!(MAX_EXPORT_DEPTH, 59);
    let entry = id();
    let creds = vault([(entry, password_entry(Some("u"), None, "pw"))]);
    let mut top = chain(59);
    top.settings = cred(entry);
    let tree = Tree::from_children(vec![top]);
    for credentials in [Some(&creds), None] {
        let back = assert_round_trips(&tree, credentials);
        assert_eq!(back.rows().len(), 59);
    }
}

#[test]
fn passwords_at_the_limit_import_again() {
    let entry = id();
    let creds = vault([(entry, password_entry(Some("u"), None, "pw"))]);
    let tree = Tree::from_children(
        (0..MAX_EXPORT_PASSWORDS)
            .map(|_| ssh("c", cred(entry)))
            .collect(),
    );
    let back = assert_round_trips(&tree, Some(&creds));
    assert_eq!(back.export.passwords, 1999);
    assert_eq!(back.import.entries.len(), 1);
}

#[test]
fn non_ascii_names_passwords_and_master_survive() {
    let entry = id();
    let creds = vault([(
        entry,
        password_entry(
            Some("Jürgen 用户"),
            Some("Домен"),
            "pässwörd-密码-🔑-e\u{301}",
        ),
    )]);
    let tree = Tree::from_children(vec![described(
        folder(
            "Büro 办公室 🏢",
            cred(entry),
            vec![hosted(rdp("Rechner 💻", none()), "bücher.example")],
        ),
        "Beschreibung: äöüß 描述 🎉",
    )]);
    // the master password stays within U+00FF, which is all mRemoteNG can use
    let master = "Meister-Schlüssel §°ÿ";
    let back = round_trip_with(&tree, None, Some(&creds), master);
    assert_eq!(
        back.rows(),
        effective(tree.children(), &source_logins(&creds))
    );
    assert!(back.export.report.problems.is_empty());
}

#[test]
fn an_empty_tree_and_an_empty_folder_import_as_empty() {
    let none_at_all = ExportCredentials::new();
    for credentials in [Some(&none_at_all), None] {
        let back = assert_round_trips(&Tree::from_children(Vec::new()), credentials);
        assert!(back.nodes().is_empty());
        let tree = Tree::from_children(vec![folder("empty", none(), vec![])]);
        let back = assert_round_trips(&tree, credentials);
        let [only] = back.nodes() else {
            panic!("one folder");
        };
        assert_eq!(only.name, "empty");
        assert!(matches!(&only.kind, NodeKind::Folder { children } if children.is_empty()));
        assert!(back.import.entries.is_empty());
    }
}

#[test]
fn unset_stays_unset_where_the_format_can_say_it() {
    fn all_default(nodes: &[Node]) -> usize {
        nodes
            .iter()
            .map(|n| {
                assert_eq!(n.settings, Settings::default(), "{}", n.name);
                match &n.kind {
                    NodeKind::Folder { children } => 1 + all_default(children),
                    NodeKind::Connection { .. } => 1,
                }
            })
            .sum()
    }
    let tree = Tree::from_children(vec![
        folder(
            "a",
            none(),
            vec![
                folder("b", none(), vec![ssh("deep", none())]),
                ssh("s", none()),
            ],
        ),
        ssh("top", none()),
    ]);
    let none_at_all = ExportCredentials::new();
    for credentials in [Some(&none_at_all), None] {
        let back = assert_round_trips(&tree, credentials);
        assert_eq!(all_default(back.nodes()), 5);
    }
}

fn differing(source: &[Row], back: &[Row]) -> BTreeSet<String> {
    assert_eq!(source.len(), back.len());
    source
        .iter()
        .zip(back)
        .filter(|(a, b)| a != b)
        .map(|(a, b)| {
            assert_eq!(a.path, b.path);
            a.path.join(" / ")
        })
        .collect()
}

#[test]
fn only_the_named_cases_differ() {
    let [with_password, key, corp, no_domain] = std::array::from_fn(|_| id());
    let creds = vault([
        (with_password, password_entry(Some("u"), None, "folder-pw")),
        (key, key_entry(Some("deploy"))),
        (corp, password_entry(Some("u"), Some("CORP"), "corp-pw")),
        (no_domain, password_entry(Some("v"), None, "child-pw")),
    ]);
    let tree = Tree::from_children(vec![
        folder(
            "passwords",
            cred(with_password),
            vec![ssh("key", cred(key)), ssh("plain", none())],
        ),
        folder(
            "corp",
            cred(corp),
            vec![rdp("no-domain", cred(no_domain)), rdp("plain", none())],
        ),
    ]);
    let back = round_trip(&tree, Some(&creds));
    let source = effective(tree.children(), &source_logins(&creds));
    let expected: BTreeSet<String> = ["passwords / key", "corp / no-domain"]
        .map(str::to_owned)
        .into();
    assert_eq!(differing(&source, &back.rows()), expected);
    let named: Vec<(&str, &str)> = back
        .export
        .report
        .problems
        .iter()
        .map(|l| (l.path.as_str(), l.text.as_str()))
        .collect();
    assert_eq!(
        named,
        [
            ("passwords / key", empty_here("password").as_str()),
            ("corp / no-domain", empty_here("domain").as_str()),
        ]
    );
}

/// Many combinations of settings and entries over two folder levels, through the real file: a
/// connection differs after the import exactly when a "fernjo would take the folder's value" line
/// names it.
#[test]
fn a_sweep_differs_only_where_a_line_says_so() {
    let [full, bare, key, empty, gone] = std::array::from_fn(|_| id());
    let creds = vault([
        (full, password_entry(Some("pu"), Some("PD"), "pw-full")),
        (bare, password_entry(None, None, "pw-bare")),
        (key, key_entry(Some("ku"))),
        (empty, password_entry(Some("eu"), Some("ED"), "")),
    ]);
    let domain = |value: &str| Settings {
        domain: Some(value.to_owned()),
        ..none()
    };
    let login = |entry: CredentialId, value: &str| Settings {
        credential: Some(entry),
        ..domain(value)
    };
    let depth = Settings {
        rdp_color_depth: Some(16),
        ..none()
    };
    let variants = [
        none(),
        cred(full),
        cred(bare),
        cred(key),
        cred(empty),
        cred(gone),
        user("own"),
        user(" "),
        domain("OWN"),
        domain(" "),
        login(bare, "A"),
        login(full, "B"),
        port(2222),
        port(22),
        size(800, 600),
        depth,
    ];
    let mut reported = 0;
    for top in &variants {
        for leaf in &variants {
            let tree = Tree::from_children(vec![folder(
                "t",
                top.clone(),
                vec![
                    rdp("r", leaf.clone()),
                    ssh("s", leaf.clone()),
                    folder("f", leaf.clone(), vec![rdp("below", none())]),
                    folder("shells", none(), vec![ssh("x", leaf.clone())]),
                    rdp("plain", none()),
                ],
            )]);
            for credentials in [Some(&creds), None] {
                let logins = credentials.map(source_logins).unwrap_or_default();
                let source = effective(tree.children(), &logins);
                let back = round_trip(&tree, credentials);
                let connections: BTreeSet<String> = source
                    .iter()
                    .filter(|r| r.session.is_some())
                    .map(|r| r.path.join(" / "))
                    .collect();
                let named: BTreeSet<String> = back
                    .export
                    .report
                    .problems
                    .iter()
                    .filter(|l| l.text.contains("fernjo would take the folder's value"))
                    .map(|l| l.path.clone())
                    .filter(|p| connections.contains(p))
                    .collect();
                assert_eq!(
                    differing(&source, &back.rows()),
                    named,
                    "top {top:?}, leaf {leaf:?}, passwords {}",
                    credentials.is_some()
                );
                reported += named.len();
            }
        }
    }
    assert!(reported > 50, "{reported}");
}
