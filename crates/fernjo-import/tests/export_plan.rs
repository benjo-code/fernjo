mod export_support;

use export_support::*;
use fernjo_core::{
    CredentialId, Node, NodeId, NodeKind, Protocol, RdpResolution, Settings, Tree, is_valid_domain,
    resolve,
};
use fernjo_import::mremoteng::export::{
    DEFAULT_KEY_ITERATIONS, EXPORT_ITERATIONS, ExportCredentials, ExportError, ExportNode,
    ExportPlan, MAX_EXPORT_DEPTH, MAX_EXPORT_PASSWORDS, MIN_MASTER_PASSWORD_CHARS, check_master,
    plan, referenced_credentials,
};
use fernjo_import::mremoteng::file::Inherit;
use fernjo_import::mremoteng::{
    Clipped, PlannedEntry, RawDocument, RawKind, RawNode, plan as import_plan,
};
use fernjo_import::report::ReportLine;
use fernjo_vault::Secret;
use secrecy::{ExposeSecret, SecretString};
use zeroize::Zeroizing;

const SENTINEL: &str = "SENTINEL-export-password-5e1f";

fn run(nodes: Vec<Node>, credentials: Option<&ExportCredentials>) -> ExportPlan {
    plan(&Tree::from_children(nodes), None, credentials).unwrap()
}

fn refused(nodes: Vec<Node>, credentials: Option<&ExportCredentials>) -> ExportError {
    plan(&Tree::from_children(nodes), None, credentials).unwrap_err()
}

fn lines(list: &[ReportLine]) -> Vec<(&str, &str)> {
    list.iter()
        .map(|l| (l.path.as_str(), l.text.as_str()))
        .collect()
}

const ALL_BUT_PASSWORD: Inherit = Inherit {
    username: true,
    password: true,
    domain: true,
    port: true,
    resolution: true,
    colors: true,
};

const LEFT_OUT: &str =
    "its credential is not in the file; a username or domain stored only there is missing";

fn too_long(field: &str) -> String {
    format!(
        "its {field} is longer than fernjo reads; fernjo would shorten or drop it when importing"
    )
}

fn removed(field: &str) -> String {
    format!("characters that cannot be written were removed from its {field}")
}

#[test]
fn without_passwords_values_come_from_the_tree_only() {
    let entry = id();
    let p = run(vec![ssh("a", cred(entry))], None);
    let a = &p.nodes[0];
    assert_eq!(a.username, "");
    assert_eq!(a.domain, "");
    assert_eq!(password(a), None);
    assert!(!a.inherit.password);
    assert_eq!(p.passwords, 0);
    assert_eq!(
        lines(&p.report.partial),
        [
            (
                "",
                "1 credential reference left out (exported without passwords)"
            ),
            ("a", LEFT_OUT),
        ]
    );
    assert!(p.report.problems.is_empty());
    assert!(p.report.skipped.is_empty());
    assert_eq!(p.report.counts.ssh, 1);
    assert_eq!(p.report.counts.credentials, 0);
    assert_eq!(p.report.counts.partial, 2);
}

#[test]
fn without_passwords_setters_are_counted_and_connections_below_are_named() {
    let entry = id();
    let p = run(
        vec![folder(
            "f",
            cred(entry),
            vec![ssh("a", none()), rdp("b", cred(id()))],
        )],
        None,
    );
    // the folder is counted but not named: only connections miss a value
    assert_eq!(
        lines(&p.report.partial),
        [
            (
                "",
                "2 credential references left out (exported without passwords)"
            ),
            ("f / a", LEFT_OUT),
            ("f / b", LEFT_OUT),
        ]
    );
    assert!(p.report.problems.is_empty());
}

#[test]
fn a_password_entry_supplies_username_domain_and_password() {
    let entry = id();
    let creds = vault([(
        entry,
        password_entry(Some(" entryuser "), Some(" ENTRY "), "pw"),
    )]);
    let mut own = cred(entry);
    own.username = Some(" treeuser ".to_owned());
    own.domain = Some("TREE".to_owned());
    let p = run(vec![rdp("a", own), ssh("b", cred(entry))], Some(&creds));
    let (a, b) = (&p.nodes[0], &p.nodes[1]);
    assert_eq!(a.username, "treeuser");
    assert_eq!(a.domain, "ENTRY");
    assert_eq!(password(a), Some("pw"));
    assert_eq!(b.username, "entryuser");
    assert_eq!(b.domain, "ENTRY");
    assert_eq!(password(b), Some("pw"));
    assert_eq!(p.passwords, 2);
    assert_eq!(p.report.counts.credentials, 2);
    assert!(p.report.partial.is_empty());
    assert!(p.report.problems.is_empty());
}

#[test]
fn only_the_setter_writes_the_password_and_children_take_the_other_values() {
    let entry = id();
    let creds = vault([(entry, password_entry(Some("u"), Some("D"), "pw"))]);
    let p = run(
        vec![folder("f", cred(entry), vec![rdp("c", none())])],
        Some(&creds),
    );
    let c = &p.nodes[0].children[0];
    assert_eq!((c.username.as_str(), c.domain.as_str()), ("u", "D"));
    assert_eq!(password(c), None);
    assert_eq!(c.inherit, ALL_BUT_PASSWORD);
    assert!(!p.nodes[0].inherit.password);
    assert_eq!(p.passwords, 1);
}

#[test]
fn an_unusable_entry_domain_or_a_blank_value_counts_as_unset() {
    let (invalid, blank) = (id(), id());
    let creds = vault([
        (
            invalid,
            password_entry(Some("  "), Some("BAD\u{1}DOMAIN"), "pw"),
        ),
        (blank, password_entry(Some("entry"), Some("  "), "pw")),
    ]);
    let tree = Settings {
        domain: Some("TREE".to_owned()),
        username: Some("above".to_owned()),
        ..none()
    };
    let mut blank_here = cred(blank);
    blank_here.username = Some("   ".to_owned());
    blank_here.domain = Some(" ".to_owned());
    let p = run(
        vec![folder(
            "f",
            tree,
            vec![rdp("a", cred(invalid)), rdp("b", blank_here)],
        )],
        Some(&creds),
    );
    let c = &p.nodes[0].children;
    assert_eq!(
        (c[0].username.as_str(), c[0].domain.as_str()),
        ("above", "TREE")
    );
    // a blank setting hides the folder's value, as when connecting; the entry fills in
    assert_eq!(
        (c[1].username.as_str(), c[1].domain.as_str()),
        ("entry", "")
    );
    assert!(!c[1].inherit.username);
    assert!(!c[1].inherit.domain);
    assert_eq!(
        lines(&p.report.problems),
        [("f / b", empty_here("domain").as_str())]
    );
}

#[test]
fn a_private_key_entry_supplies_its_username_to_ssh_and_folders_only() {
    let entry = id();
    let creds = vault([(entry, key_entry(Some("deploy")))]);
    let p = run(
        vec![folder(
            "f",
            cred(entry),
            vec![ssh("s", none()), rdp("r", none())],
        )],
        Some(&creds),
    );
    let f = &p.nodes[0];
    assert_eq!(f.username, "deploy");
    assert_eq!(f.children[0].username, "deploy");
    assert_eq!(f.children[1].username, "");
    for n in [f, &f.children[0], &f.children[1]] {
        assert_eq!(n.domain, "");
        assert_eq!(password(n), None);
    }
    assert_eq!(p.passwords, 0);
    assert_eq!(
        lines(&p.report.partial),
        [(
            "f",
            "uses a private key, which mRemoteNG has no place for; it has no password in the file"
        )]
    );
    assert_eq!(
        lines(&p.report.problems),
        [("f / r", empty_here("username").as_str())]
    );
}

#[test]
fn missing_and_empty_entries_are_reported_on_their_setter() {
    let (gone, empty) = (id(), id());
    let creds = vault([(empty, password_entry(None, None, ""))]);
    let p = run(
        vec![
            folder("f", cred(gone), vec![ssh("below", none())]),
            ssh("e", cred(empty)),
        ],
        Some(&creds),
    );
    assert_eq!(
        lines(&p.report.partial),
        [
            (
                "f",
                "its stored credential no longer exists; it has no password in the file"
            ),
            (
                "e",
                "its stored password is empty; it has no password in the file"
            ),
        ]
    );
    assert_eq!(password(&p.nodes[0]), None);
    assert_eq!(password(&p.nodes[1]), None);
    assert!(!p.nodes[1].inherit.password);
    assert_eq!(p.passwords, 0);
    assert!(p.report.problems.is_empty());
}

#[test]
fn a_setter_without_a_password_below_a_written_one_is_reported() {
    let (written, key, gone, empty) = (id(), id(), id(), id());
    let creds = vault([
        (written, password_entry(None, None, "pw")),
        (key, key_entry(None)),
        (empty, password_entry(None, None, "")),
    ]);
    // the password sits two levels up, past a folder that sets nothing
    let p = run(
        vec![folder(
            "a",
            cred(written),
            vec![folder(
                "b",
                none(),
                vec![
                    ssh("k", cred(key)),
                    ssh("g", cred(gone)),
                    ssh("e", cred(empty)),
                    ssh("i", none()),
                ],
            )],
        )],
        Some(&creds),
    );
    let text = empty_here("password");
    assert_eq!(
        lines(&p.report.problems),
        [
            ("a / b / k", text.as_str()),
            ("a / b / g", text.as_str()),
            ("a / b / e", text.as_str()),
        ]
    );
    assert_eq!(p.report.counts.problems, 3);
}

#[test]
fn inherit_flags_follow_equality_with_the_parent() {
    let mut top = user("admin");
    top.domain = Some("CORP".to_owned());
    top.rdp_resolution = Some(RdpResolution::Fixed {
        width: 800,
        height: 600,
    });
    top.rdp_color_depth = Some(16);
    let mut same = user("admin");
    same.domain = Some("CORP".to_owned());
    same.rdp_resolution = top.rdp_resolution;
    same.rdp_color_depth = Some(16);
    let p = run(
        vec![folder(
            "f",
            top,
            vec![
                rdp("unset", none()),
                rdp("dba", user("dba")),
                // set locally to the same values: not inherited
                rdp("same", same),
            ],
        )],
        None,
    );
    let f = &p.nodes[0];
    assert!(!f.inherit.username);
    assert!(!f.inherit.domain);
    assert!(!f.inherit.resolution);
    assert!(!f.inherit.colors);
    let [unset, dba, same] = &f.children[..] else {
        panic!("three children");
    };
    assert_eq!(unset.username, "admin");
    assert_eq!(unset.domain, "CORP");
    assert_eq!(unset.resolution, "Res800x600");
    assert_eq!(unset.colors, "Colors16Bit");
    assert_eq!(unset.inherit, ALL_BUT_PASSWORD);
    assert_eq!(dba.username, "dba");
    assert!(!dba.inherit.username);
    assert!(dba.inherit.domain);
    // the port is the one setting `same` leaves unset
    assert_eq!(
        same.inherit,
        Inherit {
            password: true,
            port: true,
            ..Inherit::default()
        }
    );
}

#[test]
fn an_unset_top_node_inherits_with_its_default_values() {
    let p = run(vec![ssh("s", none()), rdp("r", none())], None);
    for (n, protocol, port) in [
        (&p.nodes[0], Protocol::Ssh, 22),
        (&p.nodes[1], Protocol::Rdp, 3389),
    ] {
        assert_eq!((n.protocol, n.port), (protocol, port));
        assert_eq!(n.username, "");
        assert_eq!(n.domain, "");
        assert_eq!(n.resolution, "FitToWindow");
        assert_eq!(n.colors, "Colors32Bit");
        assert_eq!(n.hostname, "host.example");
        assert!(!n.is_folder);
        assert_eq!(n.inherit, ALL_BUT_PASSWORD);
    }
    assert_eq!((p.report.counts.ssh, p.report.counts.rdp), (1, 1));
}

#[test]
fn a_set_top_node_does_not_inherit() {
    let mut s = user("u");
    s.port = Some(22);
    s.domain = Some("D".to_owned());
    s.rdp_resolution = Some(RdpResolution::Fit);
    s.rdp_color_depth = Some(32);
    let p = run(vec![ssh("s", s)], None);
    // set locally, even where the value equals the default above the top
    assert_eq!(
        p.nodes[0].inherit,
        Inherit {
            password: true,
            ..Inherit::default()
        }
    );
}

#[test]
fn a_folder_without_a_port_takes_the_shared_default_below_it() {
    let p = run(
        vec![
            folder(
                "ssh",
                none(),
                vec![folder("sub", none(), vec![ssh("a", none())])],
            ),
            folder("mixed", none(), vec![ssh("a", none()), rdp("b", none())]),
            folder("empty", none(), vec![]),
            folder("set", port(2222), vec![ssh("a", none())]),
        ],
        None,
    );
    let [only, mixed, empty, set] = &p.nodes[..] else {
        panic!("four folders");
    };
    assert!(only.is_folder);
    assert_eq!(only.hostname, "");
    assert_eq!((only.protocol, only.port), (Protocol::Ssh, 22));
    assert!(only.inherit.port);
    let sub = &only.children[0];
    assert_eq!((sub.protocol, sub.port), (Protocol::Ssh, 22));
    assert!(sub.inherit.port);
    assert!(sub.children[0].inherit.port);

    assert_eq!((mixed.protocol, mixed.port), (Protocol::Rdp, 3389));
    assert!(mixed.inherit.port);
    assert_eq!(mixed.children[0].port, 22);
    assert!(!mixed.children[0].inherit.port);
    assert!(mixed.children[1].inherit.port);

    assert_eq!((empty.protocol, empty.port), (Protocol::Rdp, 3389));
    assert!(empty.inherit.port);

    assert_eq!((set.protocol, set.port), (Protocol::Ssh, 2222));
    assert!(!set.inherit.port);
    assert_eq!(set.children[0].port, 2222);
    assert!(set.children[0].inherit.port);
    assert_eq!(p.report.counts.folders, 5);
}

#[test]
fn the_folder_default_looks_only_at_connections_without_a_port() {
    let p = run(
        vec![
            // the RDP connections have a port somewhere below, so SSH decides the default
            folder(
                "a",
                none(),
                vec![
                    ssh("s", none()),
                    rdp("own", port(3390)),
                    folder("p", port(3391), vec![rdp("via", none())]),
                ],
            ),
            // no connection without a port at all
            folder("b", none(), vec![ssh("own", port(2200))]),
            // a port, but not SSH only below
            folder("c", port(2200), vec![ssh("s", none()), rdp("r", port(1))]),
            folder("d", port(2200), vec![]),
        ],
        None,
    );
    let [a, b, c, d] = &p.nodes[..] else {
        panic!("four folders");
    };
    assert_eq!((a.protocol, a.port), (Protocol::Ssh, 22));
    let via = &a.children[2];
    assert_eq!((via.protocol, via.port), (Protocol::Rdp, 3391));
    assert!(!via.inherit.port);
    assert!(via.children[0].inherit.port);
    assert!(!a.children[1].inherit.port);
    assert_eq!((b.protocol, b.port), (Protocol::Rdp, 3389));
    assert_eq!((c.protocol, c.port), (Protocol::Rdp, 2200));
    assert_eq!((d.protocol, d.port), (Protocol::Rdp, 2200));
}

#[test]
fn a_folder_inheriting_a_port_takes_its_protocol_from_all_connections_below() {
    let p = run(
        vec![folder(
            "top",
            port(2222),
            vec![
                folder("ssh", none(), vec![ssh("s", port(5))]),
                folder("rdp", none(), vec![rdp("r", none())]),
            ],
        )],
        None,
    );
    let top = &p.nodes[0];
    assert_eq!(top.protocol, Protocol::Rdp);
    let (s, r) = (&top.children[0], &top.children[1]);
    assert_eq!((s.protocol, s.port), (Protocol::Ssh, 2222));
    assert_eq!((r.protocol, r.port), (Protocol::Rdp, 2222));
    assert!(s.inherit.port && r.inherit.port);
}

#[test]
fn named_sizes_and_depths_are_written_by_name() {
    let named = [
        (800, 600),
        (1024, 768),
        (1152, 864),
        (1280, 800),
        (1280, 1024),
        (1366, 768),
        (1440, 900),
        (1600, 900),
        (1600, 1200),
        (1680, 1050),
        (1920, 1080),
        (1920, 1200),
        (2048, 1536),
        (2560, 1440),
        (2560, 1600),
        (2560, 2048),
        (3840, 2160),
    ];
    let p = run(
        named.iter().map(|&(w, h)| rdp("r", size(w, h))).collect(),
        None,
    );
    for (n, (w, h)) in p.nodes.iter().zip(named) {
        assert_eq!(n.resolution, format!("Res{w}x{h}"));
    }
    assert!(p.report.partial.is_empty());

    let depth = |d| Settings {
        rdp_color_depth: Some(d),
        ..none()
    };
    let p = run(
        vec![
            rdp("a", depth(16)),
            rdp("b", depth(24)),
            rdp("c", depth(32)),
        ],
        None,
    );
    let written: Vec<_> = p.nodes.iter().map(|n| n.colors).collect();
    assert_eq!(written, ["Colors16Bit", "Colors24Bit", "Colors32Bit"]);
}

#[test]
fn an_unnamed_fixed_resolution_is_written_as_fit_and_reported_on_its_setter() {
    let p = run(
        vec![folder("f", size(1000, 700), vec![rdp("c", none())])],
        None,
    );
    let f = &p.nodes[0];
    assert_eq!(f.resolution, "FitToWindow");
    assert_eq!(f.children[0].resolution, "FitToWindow");
    assert!(f.children[0].inherit.resolution);
    assert_eq!(
        lines(&p.report.partial),
        [(
            "f",
            "its resolution 1000x700 has no equivalent in mRemoteNG; written as fit to window"
        )]
    );
}

/// A folder that is handed to someone must not carry a password from above that nothing in it
/// connects with.
#[test]
fn a_chosen_folder_gets_no_inherited_credential_that_nothing_in_it_uses() {
    let (admin, own) = (id(), id());
    let overridden = vec![
        ssh("c", cred(own)),
        folder("sub", cred(own), vec![ssh("d", none())]),
        folder("empty sub", none(), vec![]),
    ];
    for children in [overridden, vec![]] {
        let used = children.len();
        let chosen = folder("customer", none(), children);
        let chosen_id = chosen.id;
        let tree = Tree::from_children(vec![folder("admins", cred(admin), vec![chosen])]);

        let referenced = referenced_credentials(&tree, Some(chosen_id)).unwrap();
        assert!(!referenced.contains(&admin), "{used}: {referenced:?}");
        let creds = vault([
            (admin, password_entry(Some("admin"), Some("CORP"), SENTINEL)),
            (own, password_entry(None, None, "own-pw")),
        ]);
        let p = plan(&tree, Some(chosen_id), Some(&creds)).unwrap();
        let top = &p.nodes[0];
        assert_eq!(password(top), None, "{used}");
        assert_eq!(
            (top.username.as_str(), top.domain.as_str()),
            ("", ""),
            "{used}"
        );
        assert!(
            !format!("{:?}", p.report).contains("admin"),
            "{used}: {:?}",
            p.report
        );
    }

    // one connection below that inherits it, however deep and between whatever else: it is in
    // effect, so it is written
    let deep = folder(
        "a",
        none(),
        vec![
            folder("empty", none(), vec![]),
            folder("b", none(), vec![ssh("c", none())]),
            folder("own", cred(own), vec![ssh("d", none())]),
        ],
    );
    let chosen = folder("customer", none(), vec![ssh("own", cred(own)), deep]);
    let chosen_id = chosen.id;
    let tree = Tree::from_children(vec![folder("admins", cred(admin), vec![chosen])]);
    assert!(
        referenced_credentials(&tree, Some(chosen_id))
            .unwrap()
            .contains(&admin)
    );
}

/// A credential set on the chosen folder itself is part of what is exported, used or not.
#[test]
fn a_chosen_folder_keeps_its_own_credential() {
    let (admin, own) = (id(), id());
    let chosen = folder("customer", cred(own), vec![]);
    let chosen_id = chosen.id;
    let tree = Tree::from_children(vec![folder("admins", cred(admin), vec![chosen])]);
    assert_eq!(
        referenced_credentials(&tree, Some(chosen_id)).unwrap(),
        [own]
    );
    let creds = vault([(own, password_entry(None, None, "own-pw"))]);
    let p = plan(&tree, Some(chosen_id), Some(&creds)).unwrap();
    assert_eq!(password(&p.nodes[0]), Some("own-pw"));
}

/// fernjo takes nothing from a private-key entry for RDP, so its user name goes along only when
/// an SSH connection below inherits it.
#[test]
fn a_chosen_folder_gets_no_name_from_an_inherited_key_that_no_ssh_connection_takes() {
    let admin = id();
    let below = |extra: Vec<Node>| {
        let mut children = vec![folder("sub", none(), vec![rdp("r", none())])];
        children.extend(extra);
        let chosen = folder("customer", none(), children);
        let chosen_id = chosen.id;
        let tree = Tree::from_children(vec![folder("admins", cred(admin), vec![chosen])]);
        let creds = vault([(admin, key_entry(Some("root-admin")))]);
        plan(&tree, Some(chosen_id), Some(&creds)).unwrap()
    };

    let p = below(vec![]);
    let top = &p.nodes[0];
    assert_eq!(top.username, "");
    assert_eq!(top.children[0].username, "");
    assert_eq!(top.children[0].children[0].username, "");

    let p = below(vec![ssh("s", none())]);
    assert_eq!(p.nodes[0].username, "root-admin");
    assert_eq!(p.nodes[0].children[1].username, "root-admin");
}

#[test]
fn a_chosen_folder_gets_what_it_inherited_from_above() {
    let (outer, inner, elsewhere) = (id(), id(), id());
    let above = Settings {
        username: Some("ops".to_owned()),
        domain: Some("CORP".to_owned()),
        port: Some(2200),
        keepalive_secs: Some(10),
        credential: Some(outer),
        rdp_resolution: Some(RdpResolution::Fixed {
            width: 1920,
            height: 1080,
        }),
        rdp_color_depth: Some(24),
        rdp_clipboard: Some(false),
    };
    let chosen = folder(
        "chosen",
        none(),
        vec![ssh("c", none()), ssh("d", cred(inner))],
    );
    let chosen_id = chosen.id;
    let other = ssh("other", cred(elsewhere));
    let other_id = other.id;
    let tree = Tree::from_children(vec![folder("above", above, vec![chosen]), other]);

    assert_eq!(
        referenced_credentials(&tree, Some(chosen_id)).unwrap(),
        [outer, inner]
    );
    let creds = vault([
        (outer, password_entry(None, None, "outer-pw")),
        (inner, password_entry(None, None, "inner-pw")),
    ]);
    let p = plan(&tree, Some(chosen_id), Some(&creds)).unwrap();
    assert_eq!(p.nodes.len(), 1);
    let top = &p.nodes[0];
    assert_eq!(top.id, chosen_id);
    assert_eq!(top.name, "chosen");
    assert_eq!(top.username, "ops");
    assert_eq!(top.domain, "CORP");
    assert_eq!(top.port, 2200);
    assert_eq!(top.protocol, Protocol::Ssh);
    assert_eq!(top.resolution, "Res1920x1080");
    assert_eq!(top.colors, "Colors24Bit");
    assert_eq!(password(top), Some("outer-pw"));
    assert_eq!(top.inherit, Inherit::default());
    assert_eq!(top.children[0].inherit, ALL_BUT_PASSWORD);
    assert_eq!(password(&top.children[1]), Some("inner-pw"));
    assert_eq!((p.report.counts.folders, p.report.counts.ssh), (1, 2));
    assert_eq!(
        lines(&p.report.partial),
        [
            (
                "chosen",
                "its keepalive setting has no equivalent in mRemoteNG and is not carried over"
            ),
            (
                "chosen",
                "its clipboard setting has no equivalent in mRemoteNG and is not carried over"
            ),
        ]
    );

    let bare = plan(&tree, Some(chosen_id), None).unwrap();
    assert_eq!(
        bare.report.partial[0].text,
        "2 credential references left out (exported without passwords)"
    );

    for wrong in [NodeId::new_v4(), other_id] {
        let err = plan(&tree, Some(wrong), None).unwrap_err();
        assert_eq!(err.code(), "export_no_such_folder");
        assert_eq!(
            referenced_credentials(&tree, Some(wrong)).unwrap_err(),
            ExportError::NoSuchFolder
        );
    }
}

#[test]
fn referenced_credentials_lists_every_setter_once_in_tree_order() {
    let (a, b, c) = (id(), id(), id());
    let tree = Tree::from_children(vec![
        folder(
            "f",
            cred(a),
            vec![ssh("1", cred(b)), ssh("2", cred(a)), ssh("3", none())],
        ),
        ssh("4", cred(c)),
        ssh("5", cred(b)),
    ]);
    assert_eq!(referenced_credentials(&tree, None).unwrap(), [a, b, c]);
}

#[test]
fn an_empty_value_under_a_parent_value_is_reported() {
    let (outer, own) = (id(), id());
    let creds = vault([
        (outer, password_entry(Some("u"), Some("CORP"), "pw")),
        (own, password_entry(Some("u"), None, "pw2")),
    ]);
    let p = run(
        vec![folder("f", cred(outer), vec![rdp("c", cred(own))])],
        Some(&creds),
    );
    assert_eq!(p.nodes[0].children[0].domain, "");
    assert!(!p.nodes[0].children[0].inherit.domain);
    assert_eq!(
        lines(&p.report.problems),
        [("f / c", empty_here("domain").as_str())]
    );
}

#[test]
fn keepalive_and_clipboard_settings_are_reported() {
    let keepalive = Settings {
        keepalive_secs: Some(0),
        ..none()
    };
    let clipboard = Settings {
        rdp_clipboard: Some(true),
        ..none()
    };
    let p = run(
        vec![folder("f", keepalive, vec![rdp("c", clipboard)])],
        None,
    );
    // the child inherits the folder's keepalive and gets no line of its own for it
    assert_eq!(
        lines(&p.report.partial),
        [
            (
                "f",
                "its keepalive setting has no equivalent in mRemoteNG and is not carried over"
            ),
            (
                "f / c",
                "its clipboard setting has no equivalent in mRemoteNG and is not carried over"
            ),
        ]
    );
}

#[test]
fn level_59_is_accepted_and_60_is_refused() {
    assert_eq!(MAX_EXPORT_DEPTH, 59);
    let p = run(vec![chain(59)], None);
    assert_eq!(p.report.counts.folders, 58);
    assert_eq!(p.report.counts.ssh, 1);
    let err = refused(vec![chain(60)], None);
    assert_eq!(err.code(), "export_too_deep");
    assert!(err.to_string().contains("59"));
    assert!(err.to_string().ends_with("export a folder instead"));
    // folders count like connections
    let mut deep = folder("empty", none(), vec![]);
    for _ in 0..59 {
        deep = folder("f", none(), vec![deep]);
    }
    assert_eq!(refused(vec![deep], None), ExportError::TooDeep);
}

fn setters(count: usize, entry: CredentialId) -> Vec<Node> {
    (0..count).map(|_| ssh("c", cred(entry))).collect()
}

#[test]
fn passwords_1999_are_accepted_and_2000_refused() {
    assert_eq!(MAX_EXPORT_PASSWORDS, 1999);
    assert_eq!(EXPORT_ITERATIONS, 10_000);
    assert_eq!(DEFAULT_KEY_ITERATIONS, 1000);
    let entry = id();
    let creds = vault([(entry, password_entry(None, None, "pw"))]);
    let p = run(setters(1999, entry), Some(&creds));
    assert_eq!(p.passwords, 1999);
    assert_eq!(p.report.counts.credentials, 1999);
    let err = refused(setters(2003, entry), Some(&creds));
    assert_eq!(err, ExportError::TooManyPasswords(2003));
    assert_eq!(
        refused(setters(2000, entry), Some(&creds)).code(),
        "export_too_many_passwords"
    );
    assert!(err.to_string().contains("2003"));
    assert!(err.to_string().contains("1999"));
    assert!(err.to_string().ends_with("export a folder instead"));
    // without passwords nothing is counted
    assert_eq!(run(setters(2000, entry), None).passwords, 0);
}

#[test]
fn an_inherited_value_that_would_outgrow_the_file_is_refused_early() {
    // one long value, written on every node below it: the plan must not grow without bound
    let long = user(&"u".repeat(1024 * 1024));
    let children = (0..40).map(|_| ssh("c", none())).collect();
    let err = refused(vec![folder("f", long, children)], None);
    assert_eq!(err.code(), "export_too_large");
    assert!(err.to_string().contains("32 MiB"));
    assert!(err.to_string().ends_with("export a folder instead"));
}

#[test]
fn a_tree_with_more_nodes_than_a_file_holds_is_refused_by_the_plan() {
    // no text at all: the fixed attributes alone, more than 2 KB a node, exceed 32 MiB
    let connections = (0..20_000)
        .map(|_| {
            let mut c = ssh("", none());
            c.kind = NodeKind::Connection {
                protocol: Protocol::Ssh,
                host: String::new(),
            };
            c
        })
        .collect();
    assert_eq!(refused(connections, None), ExportError::TooLarge);
    // folders count like connections
    let folders = (0..20_000).map(|_| folder("", none(), vec![])).collect();
    assert_eq!(refused(folders, None), ExportError::TooLarge);
}

#[test]
fn unwritable_characters_are_removed_and_reported() {
    let mut s = user("us\u{1}er");
    s.domain = Some("do\u{FFFF}main".to_owned());
    let mut n = rdp("na\u{202E}me\u{FFFE}", s);
    n.description = "a\r\n\tb\u{1}\u{202E}\u{FFFE}".to_owned();
    n.kind = NodeKind::Connection {
        protocol: Protocol::Rdp,
        host: " ho\nst ".to_owned(),
    };
    let p = run(vec![n], None);
    let n = &p.nodes[0];
    assert_eq!(n.name, "name");
    assert_eq!(n.hostname, "host");
    assert_eq!(n.username, "user");
    assert_eq!(n.domain, "domain");
    assert_eq!(n.description, "a\r\n\tb");
    let expected: Vec<String> = ["name", "description", "host", "username", "domain"]
        .into_iter()
        .map(removed)
        .collect();
    assert_eq!(p.report.problems.len(), 5);
    for text in &expected {
        assert!(
            lines(&p.report.problems).contains(&("name", text.as_str())),
            "{text}"
        );
    }
}

#[test]
fn characters_removed_from_an_entry_value_are_reported() {
    let entry = id();
    let creds = vault([(
        entry,
        password_entry(Some("a\u{200E}b"), Some("C\u{200E}D"), "p\u{1}w"),
    )]);
    let p = run(vec![rdp("c", cred(entry))], Some(&creds));
    let n = &p.nodes[0];
    assert_eq!((n.username.as_str(), n.domain.as_str()), ("ab", "CD"));
    // passwords are written as they are
    assert_eq!(password(n), Some("p\u{1}w"));
    assert_eq!(
        lines(&p.report.problems),
        [
            ("c", removed("username").as_str()),
            ("c", removed("domain").as_str())
        ]
    );
}

#[test]
fn values_longer_than_the_reader_takes_are_written_in_full_and_reported() {
    // the password limit: 16 384 base64 characters hold 48 bytes of overhead and 12 240 bytes
    let (fits, over) = (id(), id());
    let creds = vault([
        (fits, password_entry(None, None, &"p".repeat(12_240))),
        (over, password_entry(None, None, &"p".repeat(12_241))),
    ]);
    let build = |name: usize, host: usize, ident: usize, description: usize, entry| {
        let mut s = cred(entry);
        s.username = Some("ü".repeat(ident));
        s.domain = Some("d".repeat(ident));
        let mut n = ssh(&"ä".repeat(name), s);
        n.description = "x".repeat(description);
        n.kind = NodeKind::Connection {
            protocol: Protocol::Ssh,
            host: "h".repeat(host),
        };
        n
    };
    let p = run(vec![build(256, 256, 256, 4096, fits)], Some(&creds));
    assert!(p.report.problems.is_empty());

    let p = run(vec![build(257, 257, 257, 4097, over)], Some(&creds));
    let n = &p.nodes[0];
    assert_eq!(n.name.chars().count(), 257);
    assert_eq!(n.hostname.len(), 257);
    assert_eq!(n.username.chars().count(), 257);
    assert_eq!(n.domain.len(), 257);
    assert_eq!(n.description.len(), 4097);
    assert_eq!(password(n).map(str::len), Some(12_241));
    let texts: Vec<&str> = p.report.problems.iter().map(|l| l.text.as_str()).collect();
    let expected: Vec<String> = [
        "name",
        "description",
        "host",
        "username",
        "domain",
        "password",
    ]
    .into_iter()
    .map(too_long)
    .collect();
    assert_eq!(texts, expected);
    // the path is cut, never the name itself
    assert_eq!(p.report.problems[0].path.chars().count(), 200);
}

#[test]
fn both_lists_are_capped_with_the_aggregate_line_first() {
    let nodes = (0..250).map(|_| ssh("a\u{1}", cred(id()))).collect();
    let p = run(nodes, None);
    assert_eq!(p.report.partial.len(), 201);
    assert_eq!(
        p.report.partial[0].text,
        "250 credential references left out (exported without passwords)"
    );
    assert_eq!(p.report.partial[200].text, "and 51 more");
    assert_eq!(p.report.counts.partial, 251);
    assert_eq!(p.report.problems.len(), 201);
    assert_eq!(p.report.problems[200].text, "and 50 more");
    assert_eq!(p.report.counts.problems, 250);
}

#[test]
fn neither_debug_nor_report_contains_a_password() {
    let entry = id();
    let creds = vault([(entry, password_entry(Some("u"), None, SENTINEL))]);
    let p = run(
        vec![folder("f", cred(entry), vec![ssh("c", cred(entry))])],
        Some(&creds),
    );
    assert_eq!(password(&p.nodes[0]), Some(SENTINEL));
    assert!(!format!("{p:?}").contains(SENTINEL));
    assert!(!serde_json::to_string(&p.report).unwrap().contains(SENTINEL));
}

#[test]
fn values_agree_with_the_cores_resolution() {
    // a mix of set, unset and blank values over three levels
    fn settings(i: usize) -> Settings {
        Settings {
            username: [None, Some(format!("u{i}")), Some(" ".to_owned())][i % 3].clone(),
            domain: [Some(format!("d{i}")), None][i % 2].clone(),
            port: (i % 4 == 1).then_some(1000 + i as u16),
            rdp_resolution: (i % 5 == 2).then_some(RdpResolution::Fixed {
                width: 800,
                height: 600,
            }),
            rdp_color_depth: (i % 3 == 2).then_some(16),
            ..none()
        }
    }
    let mut n = 0;
    let mut next = || {
        n += 1;
        settings(n)
    };
    let tree: Vec<Node> = (0..6)
        .map(|_| {
            let children = (0..4)
                .map(|_| {
                    let leaves = vec![rdp("r", next()), ssh("s", next())];
                    folder("sub", next(), leaves)
                })
                .collect();
            folder("top", next(), children)
        })
        .collect();

    fn check<'a>(ancestors: &mut Vec<&'a Node>, node: &'a Node, written: &ExportNode) {
        let r = resolve(ancestors, node);
        let text = |v: Option<String>| v.map(|s| s.trim().to_owned()).unwrap_or_default();
        assert_eq!(written.id, node.id);
        assert_eq!(written.username, text(r.username.effective));
        assert_eq!(written.domain, text(r.domain.effective));
        if let Some(port) = r.port.effective {
            assert_eq!(written.port, port);
        }
        let resolution = match r.rdp_resolution.effective {
            Some(RdpResolution::Fixed { width, height }) => format!("Res{width}x{height}"),
            _ => "FitToWindow".to_owned(),
        };
        assert_eq!(written.resolution, resolution);
        let depth = r.rdp_color_depth.effective.unwrap();
        assert_eq!(written.colors, format!("Colors{depth}Bit"));
        if let NodeKind::Folder { children } = &node.kind {
            assert_eq!(children.len(), written.children.len());
            ancestors.push(node);
            for (child, written) in children.iter().zip(&written.children) {
                check(ancestors, child, written);
            }
            ancestors.pop();
        }
    }
    let p = run(tree.clone(), None);
    assert_eq!(p.nodes.len(), tree.len());
    for (node, written) in tree.iter().zip(&p.nodes) {
        check(&mut Vec::new(), node, written);
    }
}

#[test]
fn the_master_password_needs_12_characters_as_typed() {
    assert_eq!(MIN_MASTER_PASSWORD_CHARS, 12);
    let check = |s: &str| check_master(&SecretString::from(s.to_owned()));
    for short in ["", "12345678901", "äöüäöüäöüäö"] {
        assert_eq!(check(short), Err(ExportError::MasterPasswordTooShort));
    }
    // characters, not bytes; spaces count
    for long in ["123456789012", "äöüäöüäöüäöü", "            "] {
        assert_eq!(check(long), Ok(()));
    }
}

#[test]
fn every_error_has_its_code() {
    for (error, code) in [
        (ExportError::NoSuchFolder, "export_no_such_folder"),
        (ExportError::TooDeep, "export_too_deep"),
        (
            ExportError::TooManyPasswords(2000),
            "export_too_many_passwords",
        ),
        (ExportError::TooLarge, "export_too_large"),
        (
            ExportError::MasterPasswordTooShort,
            "master_password_too_short",
        ),
        (
            ExportError::MasterPasswordMissing,
            "export_master_password_missing",
        ),
        (ExportError::Encryption, "export_failed"),
    ] {
        assert_eq!(error.code(), code);
        assert!(!error.to_string().is_empty());
    }
}

/// The `(path, what)` of every "has no ... here" line.
fn gaps(p: &ExportPlan) -> Vec<(&str, &str)> {
    p.report
        .problems
        .iter()
        .filter_map(|l| {
            let what = ["username", "domain", "password"]
                .into_iter()
                .find(|what| l.text == empty_here(what))?;
            Some((l.path.as_str(), what))
        })
        .collect()
}

#[test]
fn every_node_below_a_password_gap_is_reported() {
    let (written, key, own) = (id(), id(), id());
    let creds = vault([
        (written, password_entry(None, None, "pw")),
        (key, key_entry(None)),
        (own, password_entry(None, None, "pw2")),
    ]);
    let p = run(
        vec![folder(
            "a",
            cred(written),
            vec![
                folder(
                    "b",
                    cred(key),
                    vec![
                        ssh("c", none()),
                        folder("d", none(), vec![rdp("e", none())]),
                        // a password of its own ends the gap, for it and below it
                        folder("f", cred(own), vec![ssh("g", none())]),
                    ],
                ),
                ssh("beside", none()),
            ],
        )],
        Some(&creds),
    );
    assert_eq!(
        gaps(&p),
        [
            ("a / b", "password"),
            ("a / b / c", "password"),
            ("a / b / d", "password"),
            ("a / b / d / e", "password"),
        ]
    );
}

#[test]
fn every_node_below_a_username_or_domain_gap_is_reported() {
    let (written, bare) = (id(), id());
    let creds = vault([
        (written, password_entry(Some("x"), Some("CORP"), "pw")),
        (bare, password_entry(None, None, "pw2")),
    ]);
    // b's own entry has neither value, and nothing in the tree sets one
    let p = run(
        vec![folder(
            "a",
            cred(written),
            vec![folder(
                "b",
                cred(bare),
                vec![
                    rdp("c", none()),
                    // fernjo ignores the domain for SSH, so only the user name differs
                    ssh("s", none()),
                    folder("d", user("own"), vec![rdp("e", none())]),
                ],
            )],
        )],
        Some(&creds),
    );
    assert_eq!(
        gaps(&p),
        [
            ("a / b", "username"),
            ("a / b", "domain"),
            ("a / b / c", "username"),
            ("a / b / c", "domain"),
            ("a / b / s", "username"),
            ("a / b / d", "domain"),
            ("a / b / d / e", "domain"),
        ]
    );
}

#[test]
fn a_value_further_down_ends_the_gap_and_a_blank_one_opens_it_again() {
    let mut top = user("x");
    top.domain = Some("CORP".to_owned());
    let mut blank = user(" ");
    blank.domain = Some(String::new());
    let mut own = user("own");
    own.domain = Some("OWN".to_owned());
    let p = run(
        vec![folder(
            "a",
            top,
            vec![folder(
                "b",
                blank.clone(),
                vec![
                    rdp("unset", none()),
                    folder("c", own, vec![rdp("d", none()), rdp("e", blank.clone())]),
                    // blank below an already empty folder: the value two levels up still counts
                    rdp("f", blank),
                ],
            )],
        )],
        None,
    );
    let expected: Vec<(&str, &str)> = ["a / b", "a / b / unset", "a / b / c / e", "a / b / f"]
        .into_iter()
        .flat_map(|path| [(path, "username"), (path, "domain")])
        .collect();
    assert_eq!(gaps(&p), expected);
}

#[test]
fn a_key_folders_username_is_missing_on_rdp_connections_at_any_depth() {
    let key = id();
    let creds = vault([(key, key_entry(Some("deploy")))]);
    let p = run(
        vec![folder(
            "f",
            cred(key),
            vec![folder(
                "sub",
                none(),
                vec![rdp("r", none()), ssh("s", none())],
            )],
        )],
        Some(&creds),
    );
    assert_eq!(gaps(&p), [("f / sub / r", "username")]);
}

#[test]
fn a_value_that_cleans_to_blank_is_written_empty() {
    let p = run(
        vec![folder("f", user("x"), vec![ssh("c", user("\u{1} \u{1}"))])],
        None,
    );
    assert_eq!(p.nodes[0].children[0].username, "");
    assert_eq!(gaps(&p), [("f / c", "username")]);
}

#[test]
fn nothing_above_a_chosen_folder_opens_a_gap() {
    let (written, key) = (id(), id());
    let creds = vault([
        (written, password_entry(Some("x"), Some("CORP"), "pw")),
        (key, key_entry(None)),
    ]);
    let chosen = folder("b", cred(key), vec![rdp("c", none())]);
    let chosen_id = chosen.id;
    let tree = Tree::from_children(vec![folder("a", cred(written), vec![chosen])]);
    let p = plan(&tree, Some(chosen_id), Some(&creds)).unwrap();
    assert!(p.report.problems.is_empty());
    // the whole tree has the folder above in the file: three gaps on both nodes below it
    let whole = plan(&tree, None, Some(&creds)).unwrap();
    assert_eq!(gaps(&whole).len(), 6);
}

#[test]
fn without_passwords_only_tree_values_open_a_gap() {
    let (written, key) = (id(), id());
    let p = run(
        vec![
            folder(
                "a",
                cred(written),
                vec![folder("b", cred(key), vec![rdp("c", none())])],
            ),
            folder(
                "g",
                user("x"),
                vec![folder("p", user(""), vec![ssh("c", none())])],
            ),
        ],
        None,
    );
    assert_eq!(gaps(&p), [("g / p", "username"), ("g / p / c", "username")]);
}

/// The planned node as the importer reads it from the file the writer will produce.
fn raw(n: &ExportNode) -> RawNode {
    RawNode {
        kind: if n.is_folder {
            RawKind::Container
        } else {
            RawKind::Connection
        },
        name: n.name.clone(),
        description: n.description.clone(),
        hostname: n.hostname.clone(),
        protocol: match n.protocol {
            Protocol::Ssh => "SSH2",
            Protocol::Rdp => "RDP",
        }
        .to_owned(),
        port: Some(u32::from(n.port)),
        port_invalid: None,
        username: n.username.clone(),
        domain: n.domain.clone(),
        password: password(n).map(|p| Zeroizing::new(p.to_owned())),
        password_error: false,
        inherit: n.inherit,
        putty_session: String::new(),
        resolution: n.resolution.clone(),
        colors: n.colors.to_owned(),
        clipped: Clipped::default(),
        children: n.children.iter().map(raw).collect(),
    }
}

/// A value as connecting reads it: trimmed, blank is none.
fn non_blank(value: Option<String>) -> Option<String> {
    value.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())
}

/// The import of a planned export, to compare node by node.
struct Reimport<'a> {
    entries: &'a [PlannedEntry],
    /// `(path, what)` of every value fernjo reads differently from what the file says.
    differing: Vec<(String, &'static str)>,
}

impl<'a> Reimport<'a> {
    /// Compares what each node says in the file with what fernjo makes of it after importing
    /// that file (as when connecting: the credential's domain wins, its username fills in).
    /// `in_effect` is the password of the credential in effect above, which only a node that
    /// does not inherit its password changes.
    fn compare<'n>(
        &mut self,
        written: &[ExportNode],
        imported: &'n [Node],
        in_effect: Option<&str>,
        ancestors: &mut Vec<&'n Node>,
        above: &str,
    ) {
        assert_eq!(written.len(), imported.len());
        for (w, node) in written.iter().zip(imported) {
            let path = format!("{above}{}", w.name);
            let in_effect = if w.inherit.password {
                in_effect
            } else {
                password(w)
            };
            let r = resolve(ancestors, node);
            let entry: Option<&'a PlannedEntry> = r
                .credential
                .effective
                .and_then(|id| self.entries.iter().find(|e| e.id == id));
            let username = non_blank(r.username.effective)
                .or_else(|| non_blank(entry.and_then(|e| e.entry.username.clone())));
            // only a connection reads the credential; a folder shows what the tree says
            let domain = entry
                .filter(|_| !w.is_folder)
                .and_then(|e| non_blank(e.entry.domain.clone()))
                .filter(|d| is_valid_domain(d))
                .or_else(|| non_blank(r.domain.effective));
            let read = entry.map(|e| match &e.entry.secret {
                Secret::Password { password } => password.expose_secret(),
                Secret::PrivateKey { .. } => panic!("the importer makes no keys"),
            });
            let mut check = |same: bool, what: &'static str| {
                if !same {
                    self.differing.push((path.clone(), what));
                }
            };
            check(username.unwrap_or_default() == w.username, "username");
            // fernjo ignores the domain for SSH
            let ssh = !w.is_folder && w.protocol == Protocol::Ssh;
            check(ssh || domain.unwrap_or_default() == w.domain, "domain");
            check(read == in_effect, "password");
            // No line is ever about these, so any difference fails the comparison.
            if !w.is_folder {
                check(r.port.effective == Some(w.port), "port");
            }
            if !w.is_folder && !ssh {
                let resolution = match r.rdp_resolution.effective {
                    Some(RdpResolution::Fixed { width, height }) => format!("Res{width}x{height}"),
                    _ => "FitToWindow".to_owned(),
                };
                check(resolution == w.resolution, "resolution");
                let depth = r.rdp_color_depth.effective.unwrap_or_default();
                check(format!("Colors{depth}Bit") == w.colors, "colors");
            }
            if let NodeKind::Folder { children } = &node.kind {
                ancestors.push(node);
                let above = format!("{path} / ");
                self.compare(&w.children, children, in_effect, ancestors, &above);
                ancestors.pop();
            }
        }
    }
}

#[test]
fn the_lines_name_exactly_the_nodes_the_importer_reads_differently() {
    let ids: [CredentialId; 6] = std::array::from_fn(|_| id());
    let [full, bare, key, bare_key, empty, gone] = ids;
    let creds = vault([
        (full, password_entry(Some("pu"), Some("PD"), "pw-full")),
        (bare, password_entry(None, None, "pw-bare")),
        (key, key_entry(Some("ku"))),
        (bare_key, key_entry(None)),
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
        cred(bare_key),
        cred(empty),
        cred(gone),
        user("own"),
        user(" "),
        domain("OWN"),
        domain(" "),
        login(bare, "A"),
        login(full, "B"),
        login(gone, "C"),
        port(2222),
        size(800, 600),
        depth,
    ];
    let mut reported = 0;
    for top in &variants {
        for middle in &variants {
            for leaf in &variants {
                let tree = vec![folder(
                    "t",
                    top.clone(),
                    vec![folder(
                        "m",
                        middle.clone(),
                        vec![
                            rdp("r", leaf.clone()),
                            ssh("s", leaf.clone()),
                            folder("f", leaf.clone(), vec![rdp("below", none())]),
                            folder("shells", none(), vec![ssh("x", leaf.clone())]),
                        ],
                    )],
                )];
                for credentials in [Some(&creds), None] {
                    let p = run(tree.clone(), credentials);
                    let document = RawDocument {
                        nodes: p.nodes.iter().map(raw).collect(),
                    };
                    let imported = import_plan(&document, "2026-11-28", &[]);
                    let NodeKind::Folder { children } = &imported.folder.kind else {
                        panic!("the import is a folder");
                    };
                    let mut reimport = Reimport {
                        entries: &imported.entries,
                        differing: Vec::new(),
                    };
                    reimport.compare(&p.nodes, children, None, &mut Vec::new(), "");
                    let lines: Vec<(String, &str)> = gaps(&p)
                        .into_iter()
                        .map(|(path, what)| (path.to_owned(), what))
                        .collect();
                    assert_eq!(
                        lines,
                        reimport.differing,
                        "top {top:?}, middle {middle:?}, leaf {leaf:?}, passwords {}",
                        credentials.is_some()
                    );
                    reported += lines.len();
                }
            }
        }
    }
    assert!(reported > 1000, "{reported}");
}
