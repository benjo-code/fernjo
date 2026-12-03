//! The written `confCons.xml`: its shape, its protection, its escaping and its size limit.

mod export_support;

use export_support::*;
use fernjo_core::{Node, NodeId, NodeKind, Protocol, Settings, Tree};
use fernjo_import::error::ImportError;
use fernjo_import::mremoteng::crypto::decrypt;
use fernjo_import::mremoteng::export::{
    ExportCredentials, ExportError, ExportPlan, check_master, plan,
};
use fernjo_import::mremoteng::file::{MAX_FILE_BYTES, MAX_NAME_CHARS};
use fernjo_import::mremoteng::write::{MIN_NODE_BYTES, write};
use fernjo_import::mremoteng::{RawDocument, read};
use roxmltree::{Document, Node as Xml};
use secrecy::SecretString;

const FIXTURE: &str = include_str!("fixtures/owner-confCons.xml");
const MASTER: &str = "correct horse battery";
const SENTINEL: &str = "SENTINEL-written-password-8c2d";

fn secret(s: &str) -> SecretString {
    SecretString::from(s.to_owned())
}

fn run(nodes: Vec<Node>, credentials: Option<&ExportCredentials>) -> ExportPlan {
    plan(&Tree::from_children(nodes), None, credentials).unwrap()
}

/// A folder with one SSH and one RDP connection, the folder's password entry set.
fn small(with_passwords: bool) -> ExportPlan {
    let entry = id();
    let creds = vault([(entry, password_entry(Some("u"), None, SENTINEL))]);
    run(
        vec![folder(
            "f",
            cred(entry),
            vec![ssh("s", none()), rdp("r", none())],
        )],
        with_passwords.then_some(&creds),
    )
}

fn text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).unwrap()
}

fn names(node: Xml<'_, '_>) -> Vec<String> {
    node.attributes().map(|a| a.name().to_owned()).collect()
}

/// Every `Node` element, in document order.
fn elements<'a, 'i>(document: &'a Document<'i>) -> Vec<Xml<'a, 'i>> {
    document
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "Node")
        .collect()
}

fn of_type<'a, 'i>(document: &'a Document<'i>, kind: &str) -> Xml<'a, 'i> {
    elements(document)
        .into_iter()
        .find(|n| n.attribute("Type") == Some(kind))
        .unwrap()
}

#[test]
fn attribute_names_and_order_match_a_file_mremoteng_wrote() {
    let bytes = write(&small(false), None).unwrap();
    let ours = Document::parse(text(&bytes)).unwrap();
    let theirs = Document::parse(FIXTURE).unwrap();

    let (our_root, their_root) = (ours.root_element(), theirs.root_element());
    assert_eq!(our_root.tag_name(), their_root.tag_name());
    assert_eq!(names(our_root), names(their_root));
    for kind in ["Container", "Connection"] {
        assert_eq!(
            names(of_type(&ours, kind)),
            names(of_type(&theirs, kind)),
            "{kind}"
        );
    }
    assert!(text(&bytes).starts_with(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<mrng:Connections xmlns:mrng=\"http://mremoteng.org\" "
    ));
}

#[test]
fn what_fernjo_has_no_setting_for_gets_the_fixtures_defaults() {
    const MAPPED: [&str; 12] = [
        "Name",
        "Type",
        "Descr",
        "Id",
        "Username",
        "Domain",
        "Password",
        "Hostname",
        "Protocol",
        "Port",
        "Resolution",
        "Colors",
    ];
    const INHERITED: [&str; 6] = [
        "InheritUsername",
        "InheritPassword",
        "InheritDomain",
        "InheritPort",
        "InheritResolution",
        "InheritColors",
    ];
    let bytes = write(&small(false), None).unwrap();
    let ours = Document::parse(text(&bytes)).unwrap();
    let theirs = Document::parse(FIXTURE).unwrap();
    let first = of_type(&theirs, "Connection");
    for node in elements(&ours) {
        for a in node.attributes() {
            let name = a.name();
            if name == "Expanded" {
                assert_eq!(a.value(), "false");
            } else if INHERITED.contains(&name) {
                assert!(["true", "false"].contains(&a.value()), "{name}");
            } else if name.starts_with("Inherit") {
                assert_eq!(a.value(), "false", "{name}");
            } else if !MAPPED.contains(&name) {
                assert_eq!(Some(a.value()), first.attribute(name), "{name}");
            }
        }
    }
}

#[test]
fn the_mapped_attributes_carry_the_planned_values_in_tree_order() {
    let settings = Settings {
        username: Some("admin".to_owned()),
        domain: Some("CORP".to_owned()),
        port: Some(3390),
        rdp_color_depth: Some(16),
        ..size(1920, 1080)
    };
    let below = rdp("below", none());
    let mut top = folder("top", settings, vec![below]);
    top.description = "about".to_owned();
    let last = ssh("last", none());
    let ids: [NodeId; 3] = {
        let NodeKind::Folder { children } = &top.kind else {
            panic!("a folder");
        };
        [top.id, children[0].id, last.id]
    };
    let empty = folder("empty", none(), vec![]);
    let bytes = write(&run(vec![top, empty, last], None), None).unwrap();
    let document = Document::parse(text(&bytes)).unwrap();
    let nodes = elements(&document);
    let get = |i: usize, name: &str| nodes[i].attribute(name).unwrap();

    let order: Vec<&str> = (0..nodes.len()).map(|i| get(i, "Name")).collect();
    assert_eq!(order, ["top", "below", "empty", "last"]);
    assert_eq!(nodes[1].parent(), Some(nodes[0]));
    for i in [0, 2, 3] {
        assert_eq!(nodes[i].parent(), Some(document.root_element()));
    }
    for (i, node_id) in [(0, ids[0]), (1, ids[1]), (3, ids[2])] {
        assert_eq!(get(i, "Id"), node_id.to_string());
    }
    for (name, expected) in [
        ("Type", "Container"),
        ("Expanded", "false"),
        ("Descr", "about"),
        ("Username", "admin"),
        ("Domain", "CORP"),
        ("Password", ""),
        ("Hostname", ""),
        ("Protocol", "RDP"),
        ("Port", "3390"),
        ("Resolution", "Res1920x1080"),
        ("Colors", "Colors16Bit"),
        ("PuttySession", "Default Settings"),
        ("InheritUsername", "false"),
        ("InheritPort", "false"),
    ] {
        assert_eq!(get(0, name), expected, "{name}");
    }
    for (name, expected) in [
        ("Type", "Connection"),
        ("Hostname", "host.example"),
        ("Protocol", "RDP"),
        ("Port", "3390"),
        ("InheritUsername", "true"),
        ("InheritPassword", "true"),
        ("InheritDomain", "true"),
        ("InheritPort", "true"),
        ("InheritResolution", "true"),
        ("InheritColors", "true"),
    ] {
        assert_eq!(get(1, name), expected, "{name}");
    }
    assert_eq!(nodes[1].attribute("Expanded"), None);
    assert_eq!(get(3, "Protocol"), "SSH2");
    assert_eq!(get(3, "Port"), "22");
    let root = document.root_element();
    for (name, expected) in [
        ("Name", "Connections"),
        ("Export", "false"),
        ("EncryptionEngine", "AES"),
        ("BlockCipherMode", "GCM"),
        ("FullFileEncryption", "false"),
        ("ConfVersion", "2.6"),
    ] {
        assert_eq!(root.attribute(name), Some(expected), "{name}");
    }
    assert_eq!(root.tag_name().namespace(), Some("http://mremoteng.org"));
}

#[test]
fn without_a_master_password_the_file_opens_with_the_default_key() {
    let bytes = write(&small(false), None).unwrap();
    assert!(text(&bytes).contains("KdfIterations=\"1000\""));
    let document = read(&bytes, None).unwrap();
    assert_eq!(document.nodes[0].children.len(), 2);
    assert!(document.nodes[0].password.is_none());
    assert!(!document.nodes[0].password_error);
}

#[test]
fn with_a_master_password_the_file_needs_it() {
    let master = secret(MASTER);
    let bytes = write(&small(true), Some(&master)).unwrap();
    assert!(text(&bytes).contains("KdfIterations=\"10000\""));
    assert!(!text(&bytes).contains(SENTINEL));
    assert!(!text(&bytes).contains(MASTER));
    assert!(matches!(read(&bytes, None), Err(ImportError::KeyNeeded)));
    assert!(matches!(
        read(&bytes, Some(&secret("correct horse batterz"))),
        Err(ImportError::WrongKey)
    ));
    let document = read(&bytes, Some(&master)).unwrap();
    let top = &document.nodes[0];
    assert_eq!(top.password.as_ref().map(|p| p.as_str()), Some(SENTINEL));
    assert!(top.children.iter().all(|c| c.password.is_none()));
}

#[test]
fn a_master_password_protects_a_file_without_a_single_password() {
    let master = secret(MASTER);
    let bytes = write(&small(false), Some(&master)).unwrap();
    assert!(matches!(read(&bytes, None), Err(ImportError::KeyNeeded)));
    assert!(read(&bytes, Some(&master)).is_ok());
}

/// What the root's `Protected` decrypts to under `key`.
fn marker(bytes: &[u8], key: &str, iterations: u32) -> String {
    let document = Document::parse(text(bytes)).unwrap();
    let protected = document.root_element().attribute("Protected").unwrap();
    decrypt(protected, &secret(key), iterations)
        .unwrap()
        .to_string()
}

#[test]
fn protected_says_whether_the_file_has_a_password_of_its_own() {
    // the words mRemoteNG writes: one for its default key, one for a password of the user's
    let bytes = write(&small(false), None).unwrap();
    assert_eq!(marker(&bytes, "mR3m", 1000), "ThisIsNotProtected");
    for with_passwords in [true, false] {
        let bytes = write(&small(with_passwords), Some(&secret(MASTER))).unwrap();
        assert_eq!(marker(&bytes, MASTER, 10_000), "ThisIsProtected");
    }
}

#[test]
fn passwords_are_never_written_under_the_default_key() {
    let mut p = small(true);
    let err = write(&p, None).unwrap_err();
    assert_eq!(err.code(), "export_master_password_missing");
    // also when the count does not say that there is one
    p.passwords = 0;
    assert_eq!(
        write(&p, None).unwrap_err(),
        ExportError::MasterPasswordMissing
    );
    // and when only the count says so
    let mut bare = small(false);
    bare.passwords = 1;
    assert_eq!(
        write(&bare, None).unwrap_err(),
        ExportError::MasterPasswordMissing
    );
}

#[test]
fn a_master_password_needs_12_characters() {
    for p in [small(true), small(false)] {
        assert_eq!(
            write(&p, Some(&secret("12345678901"))).unwrap_err(),
            ExportError::MasterPasswordTooShort
        );
    }
    let master = secret(&"ü".repeat(12));
    let bytes = write(&small(true), Some(&master)).unwrap();
    assert!(read(&bytes, Some(&master)).is_ok());
}

#[test]
fn a_master_password_mremoteng_cannot_use_is_refused() {
    // a euro sign, Chinese characters, and an umlaut typed as two characters
    for typed in [
        "twelve chars \u{20ac}",
        "\u{5bc6}\u{7801}\u{5bc6}\u{7801}\u{5bc6}\u{7801}\u{5bc6}\u{7801}\u{5bc6}\u{7801}\u{5bc6}\u{7801}",
        "decomposed u\u{308} here",
    ] {
        for p in [small(true), small(false)] {
            let err = write(&p, Some(&secret(typed))).unwrap_err();
            assert_eq!(err.code(), "master_password_unsupported_character");
        }
        assert_eq!(
            check_master(&secret(typed)).unwrap_err().code(),
            "master_password_unsupported_character"
        );
    }
    // everything up to U+00FF stays allowed
    check_master(&secret("Pr\u{fc}fung \u{a7}\u{b0}\u{df} \u{a0}\u{ff}")).unwrap();
}

#[test]
fn hostile_text_stays_well_formed() {
    const NAME: &str = "a<b>&\"'";
    const DESCRIPTION: &str = "x\r\n\ty]]>";
    const USER: &str = "<u a=\"1\">&amp;</u>";
    let mut first = ssh(NAME, user(USER));
    first.description = DESCRIPTION.to_owned();
    first.kind = NodeKind::Connection {
        protocol: Protocol::Ssh,
        host: "h\"/><Node a='".to_owned(),
    };
    let long = "n".repeat(100_000);
    let second = folder(&long, none(), vec![]);
    let bytes = write(&run(vec![first, second], None), None).unwrap();

    let document = Document::parse(text(&bytes)).unwrap();
    let nodes = elements(&document);
    assert_eq!(nodes.len(), 2);
    assert_eq!(nodes[0].attribute("Name"), Some(NAME));
    assert_eq!(nodes[0].attribute("Descr"), Some(DESCRIPTION));
    assert_eq!(nodes[0].attribute("Username"), Some(USER));
    assert_eq!(nodes[0].attribute("Hostname"), Some("h\"/><Node a='"));
    assert_eq!(nodes[1].attribute("Name"), Some(long.as_str()));

    let RawDocument { nodes } = read(&bytes, None).unwrap();
    assert_eq!(nodes[0].name, NAME);
    assert_eq!(nodes[0].description, DESCRIPTION);
    assert_eq!(nodes[0].username, USER);
    assert_eq!(nodes[1].name.len(), MAX_NAME_CHARS);
}

#[test]
fn the_plans_lower_bound_per_node_is_what_the_smallest_node_takes() {
    let empty = write(&run(vec![], None), None).unwrap().len();
    let written = |p: &ExportPlan| write(p, None).unwrap().len() - empty;
    let mut p = run(vec![rdp("", none())], None);
    // the shortest value every attribute can have
    let node = &mut p.nodes[0];
    node.hostname.clear();
    node.port = 1;
    node.resolution = "Res800x600".to_owned();
    assert_eq!(written(&p), MIN_NODE_BYTES);
    // each inherit flag that is off only adds to it, and so does the other protocol
    p.nodes[0].inherit.port = false;
    p.nodes[0].protocol = Protocol::Ssh;
    assert!(written(&p) > MIN_NODE_BYTES);

    // a folder takes more, with or without children
    let mut f = run(vec![folder("", none(), vec![])], None);
    f.nodes[0].port = 1;
    f.nodes[0].resolution = "Res800x600".to_owned();
    assert!(written(&f) >= MIN_NODE_BYTES);
    let mut parent = run(vec![folder("", none(), vec![rdp("", none())])], None);
    parent.nodes[0].port = 1;
    parent.nodes[0].resolution = "Res800x600".to_owned();
    let child = &mut parent.nodes[0].children[0];
    child.hostname.clear();
    child.port = 1;
    child.resolution = "Res800x600".to_owned();
    assert!(written(&parent) >= 2 * MIN_NODE_BYTES);
}

#[test]
fn the_plan_accepts_every_tree_whose_file_still_fits() {
    let empty = write(&run(vec![], None), None).unwrap().len();
    // as small as the plan makes a connection: no name, no host
    let bare = |description: usize| {
        let mut c = rdp("", none());
        c.description = "d".repeat(description);
        c.kind = NodeKind::Connection {
            protocol: Protocol::Rdp,
            host: String::new(),
        };
        c
    };
    let each = write(&run(vec![bare(0)], None), None).unwrap().len() - empty;
    let count = (MAX_FILE_BYTES - empty) / each;
    let rest = MAX_FILE_BYTES - empty - count * each;
    let tree = |rest: usize| -> Vec<Node> {
        let mut nodes: Vec<Node> = (1..count).map(|_| bare(0)).collect();
        nodes.push(bare(rest));
        nodes
    };
    // exactly at the limit: planned and written
    let bytes = write(&run(tree(rest), None), None).unwrap();
    assert_eq!(bytes.len(), MAX_FILE_BYTES);
    // one byte more: the plan does not know yet, the writer refuses
    assert_eq!(
        write(&run(tree(rest + 1), None), None).unwrap_err(),
        ExportError::TooLarge
    );
}

#[test]
fn a_file_over_32_mib_is_refused() {
    let children = (0..2000)
        .map(|_| {
            let mut c = ssh("c", none());
            // a line break takes one byte in the plan and five in the file
            c.description = "\n".repeat(4096);
            c
        })
        .collect();
    // only the escaped text does not fit, so it is the writer that refuses
    let p = run(children, None);
    let err = write(&p, None).unwrap_err();
    assert_eq!(err.code(), "export_too_large");
}

#[test]
fn many_nodes_with_little_text_are_refused_by_the_written_size() {
    // the most nodes the plan takes for sure: a few bytes more than the least each, so the file
    // does not fit
    let text = "c".len() + "host.example".len();
    let count = MAX_FILE_BYTES / (MIN_NODE_BYTES + text);
    let p = run((0..count).map(|_| ssh("c", none())).collect(), None);
    assert_eq!(write(&p, None).unwrap_err(), ExportError::TooLarge);
}

#[test]
fn a_file_of_exactly_32_mib_is_written_and_one_byte_more_is_not() {
    let mut p = run(vec![folder("f", none(), vec![ssh("c", none())])], None);
    let base = write(&p, None).unwrap().len();
    // wherever the text sits, the byte over the limit is only there once the closing tags are
    for top in [false, true] {
        let pad = |p: &mut ExportPlan, len: usize| {
            let node = if top {
                &mut p.nodes[0]
            } else {
                &mut p.nodes[0].children[0]
            };
            node.description = "d".repeat(len);
        };
        pad(&mut p, MAX_FILE_BYTES - base);
        let bytes = write(&p, None).unwrap();
        assert_eq!(bytes.len(), MAX_FILE_BYTES);
        assert!(read(&bytes, None).is_ok());
        pad(&mut p, MAX_FILE_BYTES - base + 1);
        assert_eq!(write(&p, None).unwrap_err(), ExportError::TooLarge);
        pad(&mut p, 0);
    }
}
