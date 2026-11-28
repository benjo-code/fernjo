use std::collections::HashSet;

use fernjo_core::{Node, NodeKind, Protocol, RdpResolution, Source, Tree};
use fernjo_import::mremoteng::{
    Clipped, ImportPlan, Inherit, PlannedEntry, RawDocument, RawKind, RawNode, plan, read,
};
use fernjo_import::report::ReportLine;
use fernjo_vault::Secret;
use secrecy::ExposeSecret;
use zeroize::Zeroizing;

const TODAY: &str = "2026-11-16";
const DEFAULT_KEY_XML: &[u8] = include_bytes!("fixtures/default-key.xml");

fn raw(kind: RawKind, name: &str) -> RawNode {
    RawNode {
        kind,
        name: name.to_owned(),
        description: String::new(),
        hostname: String::new(),
        protocol: String::new(),
        port: None,
        port_invalid: None,
        username: String::new(),
        domain: String::new(),
        password: None,
        password_error: false,
        inherit: Inherit::default(),
        putty_session: String::new(),
        resolution: String::new(),
        colors: String::new(),
        clipped: Clipped::default(),
        children: Vec::new(),
    }
}

fn conn(name: &str, protocol: &str, host: &str) -> RawNode {
    let mut n = raw(RawKind::Connection, name);
    n.protocol = protocol.to_owned();
    n.hostname = host.to_owned();
    n
}

fn ssh(name: &str) -> RawNode {
    conn(name, "SSH2", "host.example")
}

fn folder(name: &str, children: Vec<RawNode>) -> RawNode {
    let mut n = raw(RawKind::Container, name);
    n.children = children;
    n
}

fn inheriting(mut n: RawNode) -> RawNode {
    n.inherit = Inherit {
        username: true,
        password: true,
        domain: true,
        port: true,
        resolution: true,
        colors: true,
    };
    n
}

fn pw(mut n: RawNode, user: &str, domain: &str, password: &str) -> RawNode {
    n.username = user.to_owned();
    n.domain = domain.to_owned();
    n.password = Some(Zeroizing::new(password.to_owned()));
    n
}

fn run(nodes: Vec<RawNode>) -> ImportPlan {
    plan(&RawDocument { nodes }, TODAY, &[])
}

fn children(n: &Node) -> &[Node] {
    match &n.kind {
        NodeKind::Folder { children } => children,
        NodeKind::Connection { .. } => panic!("not a folder"),
    }
}

fn all_ids(n: &Node, out: &mut Vec<uuid::Uuid>) {
    out.push(n.id);
    if let NodeKind::Folder { children } = &n.kind {
        for c in children {
            all_ids(c, out);
        }
    }
}

fn password_of(p: &PlannedEntry) -> String {
    match &p.entry.secret {
        Secret::Password { password } => password.expose_secret().to_owned(),
        Secret::PrivateKey { .. } => panic!("not a password"),
    }
}

// ---- structure ------------------------------------------------------------

#[test]
fn containers_become_folders_and_ssh2_rdp_become_connections() {
    let p = run(vec![folder(
        "Servers",
        vec![ssh("web"), conn("desk", "RDP", "10.0.0.5")],
    )]);
    assert_eq!(p.folder.name, "Imported from mRemoteNG (2026-11-16)");
    let servers = &children(&p.folder)[0];
    assert_eq!(servers.name, "Servers");
    let kids = children(servers);
    assert!(matches!(
        kids[0].kind,
        NodeKind::Connection { protocol: Protocol::Ssh, ref host } if host == "host.example"
    ));
    assert!(matches!(
        kids[1].kind,
        NodeKind::Connection { protocol: Protocol::Rdp, ref host } if host == "10.0.0.5"
    ));
    assert_eq!(p.report.counts.folders, 1);
    assert_eq!(p.report.counts.ssh, 1);
    assert_eq!(p.report.counts.rdp, 1);
}

#[test]
fn document_order_is_kept() {
    let p = run(vec![ssh("c"), folder("a", vec![]), ssh("b")]);
    let names: Vec<_> = children(&p.folder)
        .iter()
        .map(|n| n.name.as_str())
        .collect();
    assert_eq!(names, ["c", "a", "b"]);
}

#[test]
fn folder_is_kept_when_every_child_is_skipped() {
    let p = run(vec![folder("F", vec![conn("v", "VNC", "h")])]);
    let f = &children(&p.folder)[0];
    assert!(children(f).is_empty());
    assert_eq!(p.report.counts.skipped, 1);
    assert_eq!(p.report.counts.folders, 1);
}

#[test]
fn second_import_same_day_gets_a_numbered_folder() {
    let d = RawDocument { nodes: vec![] };
    let first = "Imported from mRemoteNG (2026-11-16)".to_owned();
    let p2 = plan(&d, TODAY, std::slice::from_ref(&first));
    assert_eq!(p2.folder.name, format!("{first} (2)"));
    let second = p2.folder.name.clone();
    let p3 = plan(&d, TODAY, &[first, second]);
    assert_eq!(p3.folder.name, "Imported from mRemoteNG (2026-11-16) (3)");
}

#[test]
fn fresh_ids_are_unique() {
    let p = run(vec![
        folder(
            "F",
            vec![pw(ssh("a"), "u", "", "x"), pw(ssh("b"), "v", "", "y")],
        ),
        ssh("c"),
    ]);
    let mut ids = Vec::new();
    all_ids(&p.folder, &mut ids);
    for e in &p.entries {
        ids.push(e.id);
    }
    let set: HashSet<_> = ids.iter().collect();
    assert_eq!(set.len(), ids.len());
    let q = run(vec![ssh("c")]);
    let mut other = Vec::new();
    all_ids(&q.folder, &mut other);
    assert!(other.iter().all(|i| !set.contains(i)));
}

// ---- skipped ---------------------------------------------------------------

#[test]
fn vnc_telnet_ssh1_http_ica_are_skipped_and_listed_with_path_and_protocol() {
    let p = run(vec![folder(
        "Lab",
        vec![
            conn("a", "VNC", "h"),
            conn("b", "Telnet", "h"),
            conn("c", "SSH1", "h"),
            conn("d", "HTTPS", "h"),
            conn("e", "ICA", "h"),
            ssh("ok"),
        ],
    )]);
    assert_eq!(p.report.counts.skipped, 5);
    assert_eq!(p.report.skipped.len(), 5);
    assert_eq!(p.report.skipped[0].path, "Lab / a");
    assert!(p.report.skipped[0].text.contains("VNC"));
    assert!(p.report.skipped[2].text.contains("SSH1"));
    assert!(p.report.skipped[3].text.contains("HTTPS"));
    assert_eq!(children(&children(&p.folder)[0]).len(), 1);
}

#[test]
fn unknown_type_is_skipped_with_its_subtree() {
    let mut weird = raw(RawKind::Unknown("Gadget".to_owned()), "W");
    weird.children = vec![ssh("inner")];
    let p = run(vec![weird, ssh("after")]);
    assert_eq!(p.report.counts.skipped, 1);
    assert_eq!(p.report.counts.ssh, 1);
    assert_eq!(p.report.skipped[0].path, "W");
    assert!(p.report.skipped[0].text.contains("Gadget"));
    assert_eq!(children(&p.folder).len(), 1);
}

// ---- settings --------------------------------------------------------------

#[test]
fn inherit_flag_true_leaves_port_and_username_unset() {
    let mut n = ssh("a");
    n.port = Some(2222);
    n.username = "root".to_owned();
    let p = run(vec![inheriting(n)]);
    let s = &children(&p.folder)[0].settings;
    assert_eq!(s.port, None);
    assert_eq!(s.username, None);
}

#[test]
fn inherit_flag_false_sets_local_values() {
    let mut n = ssh("a");
    n.port = Some(2222);
    n.username = "root".to_owned();
    let p = run(vec![n]);
    let s = &children(&p.folder)[0].settings;
    assert_eq!(s.port, Some(2222));
    assert_eq!(s.username.as_deref(), Some("root"));
}

#[test]
fn port_zero_or_above_65535_is_unset_and_reported_as_a_problem() {
    let mut a = ssh("a");
    a.port = Some(0);
    let mut b = ssh("b");
    b.port = Some(65536);
    let mut c = ssh("c");
    c.port_invalid = Some("abc".to_owned());
    let mut d = ssh("d");
    d.port = Some(65535);
    let p = run(vec![a, b, c, d]);
    let kids = children(&p.folder);
    assert_eq!(kids[0].settings.port, None);
    assert_eq!(kids[1].settings.port, None);
    assert_eq!(kids[2].settings.port, None);
    assert_eq!(kids[3].settings.port, Some(65535));
    assert_eq!(p.report.counts.problems, 3);
    assert_eq!(p.report.problems[0].path, "a");
    assert!(p.report.problems[1].text.contains("65536"));
    assert!(p.report.problems[2].text.contains("abc"));
}

#[test]
fn empty_name_becomes_unnamed_and_is_reported() {
    let p = run(vec![ssh("  ")]);
    assert_eq!(children(&p.folder)[0].name, "Unnamed");
    assert_eq!(p.report.counts.problems, 1);
    assert_eq!(p.report.problems[0].path, "Unnamed");
}

#[test]
fn connection_without_host_is_kept_and_reported() {
    let p = run(vec![conn("nohost", "SSH2", "")]);
    assert_eq!(children(&p.folder).len(), 1);
    assert_eq!(p.report.counts.problems, 1);
    assert!(p.report.problems[0].text.contains("host"));
}

// ---- credentials -----------------------------------------------------------

#[test]
fn own_password_creates_an_entry_referenced_by_the_node() {
    let p = run(vec![pw(ssh("a"), "root", "", "s3cret")]);
    assert_eq!(p.entries.len(), 1);
    let e = &p.entries[0];
    assert_eq!(e.entry.username.as_deref(), Some("root"));
    assert_eq!(password_of(e), "s3cret");
    assert_eq!(children(&p.folder)[0].settings.credential, Some(e.id));
    assert_eq!(p.report.counts.credentials, 1);
}

#[test]
fn identical_username_domain_password_share_one_entry() {
    let p = run(vec![
        pw(ssh("a"), "root", "D", "same"),
        pw(ssh("b"), "root", "D", "same"),
        pw(ssh("c"), "root", "D", "other"),
        pw(ssh("d"), "root", "E", "same"),
    ]);
    assert_eq!(p.entries.len(), 3);
    let kids = children(&p.folder);
    assert_eq!(kids[0].settings.credential, kids[1].settings.credential);
    assert_ne!(kids[0].settings.credential, kids[2].settings.credential);
    assert_ne!(kids[0].settings.credential, kids[3].settings.credential);
    assert_eq!(p.report.counts.credentials, 3);
    assert_eq!(p.report.counts.shared_credentials, 1);
}

#[test]
fn entry_takes_username_and_domain_only_when_their_flags_are_false() {
    let mut a = pw(ssh("a"), "root", "CORP", "x");
    a.inherit.domain = true;
    let mut b = pw(ssh("b"), "root", "CORP", "y");
    b.inherit.username = true;
    let c = pw(ssh("c"), "", "", "z");
    let p = run(vec![a, b, c]);
    assert_eq!(p.entries[0].entry.username.as_deref(), Some("root"));
    assert_eq!(p.entries[0].entry.domain, None);
    assert_eq!(p.entries[1].entry.username, None);
    assert_eq!(p.entries[1].entry.domain.as_deref(), Some("CORP"));
    assert_eq!(p.entries[2].entry.username, None);
    assert_eq!(p.entries[2].entry.domain, None);
}

#[test]
fn inherited_password_creates_nothing() {
    let mut n = pw(ssh("a"), "root", "", "ignored");
    n.inherit.password = true;
    let p = run(vec![n]);
    assert!(p.entries.is_empty());
    assert_eq!(children(&p.folder)[0].settings.credential, None);
}

#[test]
fn password_own_username_inherited_gives_entry_without_username_and_no_node_username() {
    let mut n = pw(ssh("a"), "root", "", "x");
    n.inherit.username = true;
    let p = run(vec![n]);
    assert_eq!(p.entries[0].entry.username, None);
    assert_eq!(children(&p.folder)[0].settings.username, None);
    assert!(children(&p.folder)[0].settings.credential.is_some());
}

#[test]
fn entry_names_are_username_or_user_at_domain_with_numbering() {
    let mut nameless = pw(ssh("named after me"), "", "", "4");
    nameless.inherit.username = true;
    let p = run(vec![
        pw(ssh("a"), "root", "", "1"),
        pw(ssh("b"), "root", "", "2"),
        pw(ssh("c"), "admin", "CORP", "3"),
        nameless,
    ]);
    let names: Vec<_> = p.entries.iter().map(|e| e.entry.name.as_str()).collect();
    assert_eq!(names, ["root", "root (2)", "admin@CORP", "named after me"]);
}

#[test]
fn undecryptable_password_is_reported_and_the_node_imports_without_one() {
    let mut n = ssh("a");
    n.password_error = true;
    let p = run(vec![n]);
    assert!(p.entries.is_empty());
    assert_eq!(children(&p.folder)[0].settings.credential, None);
    assert_eq!(p.report.counts.problems, 1);
    assert!(p.report.problems[0].text.contains("password"));
}

// ---- report ----------------------------------------------------------------

#[test]
fn domain_without_password_becomes_the_domain_setting() {
    let mut n = ssh("a");
    n.domain = "CORP".to_owned();
    let p = run(vec![n]);
    assert_eq!(
        children(&p.folder)[0].settings.domain.as_deref(),
        Some("CORP")
    );
    assert!(p.report.partial.is_empty());
}

#[test]
fn a_domain_with_a_password_is_on_the_setting_and_on_the_entry() {
    let p = run(vec![pw(ssh("a"), "u", "CORP", "x")]);
    assert_eq!(
        children(&p.folder)[0].settings.domain.as_deref(),
        Some("CORP")
    );
    assert_eq!(p.entries[0].entry.domain.as_deref(), Some("CORP"));
}

#[test]
fn an_inherited_domain_stays_unset() {
    let mut n = inheriting(ssh("a"));
    n.domain = "CORP".to_owned();
    assert_eq!(children(&run(vec![n]).folder)[0].settings.domain, None);
}

const NO_DOMAIN: &str = "has no domain of its own";

fn domained(mut n: RawNode, domain: &str) -> RawNode {
    n.domain = domain.to_owned();
    n
}

#[test]
fn an_empty_own_domain_below_a_folder_domain_is_reported() {
    let rdp = || conn("r", "RDP", "h");
    let mut inherits = domained(conn("inherits", "RDP", "h"), "");
    inherits.inherit.domain = true;
    // a local account: own password, own empty domain
    let local = pw(conn("local", "RDP", "h"), "admin", "", "pw");
    let through = inheriting(folder("Through", vec![rdp()]));
    let inner = domained(folder("Inner", vec![rdp()]), "LAB");
    let outer = domained(
        folder(
            "Outer",
            vec![
                local,
                folder("Sub", vec![]),
                ssh("shell"),
                inherits,
                domained(conn("own", "RDP", "h"), "OWN"),
                through,
                inner,
            ],
        ),
        "CORP",
    );
    let p = run(vec![outer]);
    for report in [&p.report, &p.report_without_passwords] {
        let got: Vec<(&str, &str)> = report
            .partial
            .iter()
            .filter(|l| l.text.contains(NO_DOMAIN))
            .map(|l| (l.path.as_str(), l.text.as_str()))
            .collect();
        let outer_line =
            "has no domain of its own in mRemoteNG; it now uses the domain of folder \"Outer\"";
        let inner_line =
            "has no domain of its own in mRemoteNG; it now uses the domain of folder \"Inner\"";
        assert_eq!(
            got,
            [
                ("Outer / local", outer_line),
                ("Outer / Sub", outer_line),
                ("Outer / Through / r", outer_line),
                ("Outer / Inner / r", inner_line),
            ]
        );
    }
}

#[test]
fn a_folder_that_only_inherits_a_domain_is_not_named_for_it() {
    // the folder's stored value is ignored because it is inherited, so nothing is taken from it
    let mut f = domained(folder("F", vec![conn("r", "RDP", "h")]), "CORP");
    f.inherit.domain = true;
    let p = run(vec![f, conn("top", "RDP", "h")]);
    assert!(p.report.partial.iter().all(|l| !l.text.contains(NO_DOMAIN)));
}

/// An RDP connection that takes its password and user name from above, with its own domain.
fn rdp_with_domain(name: &str, domain: &str) -> RawNode {
    let mut n = domained(inheriting(conn(name, "RDP", "h")), domain);
    n.inherit.domain = false;
    n
}

fn entry_domains(p: &ImportPlan) -> Vec<Option<&str>> {
    p.entries
        .iter()
        .map(|e| e.entry.domain.as_deref())
        .collect()
}

#[test]
fn an_rdp_domain_of_its_own_takes_the_domain_off_the_inherited_entry() {
    let f = pw(folder("F", vec![rdp_with_domain("r", "B")]), "u", "A", "pw");
    let p = run(vec![f]);
    // a domain on the entry would beat the connection's own when connecting
    assert_eq!(entry_domains(&p), [None]);
    let e = &p.entries[0];
    assert_eq!(e.entry.username.as_deref(), Some("u"));
    assert_eq!(e.entry.name, "u@A");
    assert_eq!(password_of(e), "pw");
    let f = &children(&p.folder)[0];
    assert_eq!(f.settings.domain.as_deref(), Some("A"));
    assert_eq!(f.settings.credential, Some(e.id));
    let r = &children(f)[0];
    assert_eq!(r.settings.domain.as_deref(), Some("B"));
    assert_eq!(r.settings.credential, None);
}

#[test]
fn ssh_connections_and_folders_with_another_domain_leave_the_entry_domain() {
    let mut shell = domained(inheriting(ssh("s")), "B");
    shell.inherit.domain = false;
    let mut sub = domained(
        inheriting(folder("Sub", vec![inheriting(ssh("below"))])),
        "C",
    );
    sub.inherit.domain = false;
    let f = pw(folder("F", vec![shell, sub]), "u", "A", "pw");
    let p = run(vec![f]);
    assert_eq!(entry_domains(&p), [Some("A")]);
}

#[test]
fn rdp_connections_with_the_same_effective_domain_leave_the_entry_domain() {
    // an own password brings its own entry, whatever the folder's one says
    let own = pw(conn("own", "RDP", "h"), "u", "B", "pw2");
    let f = pw(
        folder(
            "F",
            vec![
                inheriting(conn("inherits", "RDP", "h")),
                rdp_with_domain("same", "A"),
                rdp_with_domain("padded", " A "),
                inheriting(folder("Sub", vec![inheriting(conn("deep", "RDP", "h"))])),
                own,
            ],
        ),
        "u",
        "A",
        "pw",
    );
    let p = run(vec![f]);
    assert_eq!(entry_domains(&p), [Some("A"), Some("B")]);
}

#[test]
fn a_domain_inherited_from_a_folder_between_counts_too() {
    let mut between = domained(
        inheriting(folder("Between", vec![inheriting(conn("r", "RDP", "h"))])),
        "B",
    );
    between.inherit.domain = false;
    let p = run(vec![pw(folder("F", vec![between]), "u", "A", "pw")]);
    assert_eq!(entry_domains(&p), [None]);
}

#[test]
fn a_blank_rdp_domain_counts_as_another_one() {
    // fernjo reads a blank setting as no domain, so the entry must not bring one back
    let f = pw(
        folder("F", vec![rdp_with_domain("r", "  ")]),
        "u",
        "A",
        "pw",
    );
    assert_eq!(entry_domains(&run(vec![f])), [None]);
}

#[test]
fn one_conflict_takes_the_domain_off_a_shared_entry() {
    let first = pw(
        folder("One", vec![inheriting(conn("r", "RDP", "h"))]),
        "u",
        "A",
        "pw",
    );
    let second = pw(
        folder("Two", vec![rdp_with_domain("r", "B")]),
        "u",
        "A",
        "pw",
    );
    let other = pw(
        folder("Other", vec![inheriting(conn("r", "RDP", "h"))]),
        "u",
        "C",
        "pw",
    );
    // a later holder of the shared entry does not put the domain back
    let third = pw(conn("later", "RDP", "h"), "u", "A", "pw");
    let p = run(vec![first, second, other, third]);
    assert_eq!(entry_domains(&p), [None, Some("C")]);
    assert_eq!(p.entries[0].entry.name, "u@A");
    assert_eq!(p.report.counts.credentials, 2);
    assert_eq!(p.report.counts.shared_credentials, 1);
    let top = children(&p.folder);
    // every other user of the entry has the domain as a setting, its own or inherited
    for holder in [&top[0], &top[1], &top[3]] {
        assert_eq!(holder.settings.credential, Some(p.entries[0].id));
        assert_eq!(holder.settings.domain.as_deref(), Some("A"));
    }
    assert_eq!(children(&top[0])[0].settings.domain, None);
}

fn rdp_inheriting_display() -> RawNode {
    let mut n = conn("r", "RDP", "h");
    n.inherit.resolution = true;
    n.inherit.colors = true;
    n
}

fn displaying(mut n: RawNode, resolution: &str, colors: &str) -> RawNode {
    n.resolution = resolution.to_owned();
    n.colors = colors.to_owned();
    n
}

#[test]
fn folder_display_settings_are_read_when_an_rdp_child_inherits_them() {
    let f = displaying(
        folder("F", vec![rdp_inheriting_display()]),
        "Res1920x1080",
        "Colors16Bit",
    );
    let p = run(vec![f]);
    let f = &children(&p.folder)[0];
    assert_eq!(
        f.settings.rdp_resolution,
        Some(RdpResolution::Fixed {
            width: 1920,
            height: 1080
        })
    );
    assert_eq!(f.settings.rdp_color_depth, Some(16));
    assert_eq!(children(f)[0].settings.rdp_color_depth, None);
}

#[test]
fn folder_display_settings_nobody_inherits_stay_unset() {
    let own = displaying(conn("r", "RDP", "h"), "FitToWindow", "Colors32Bit");
    let mut shell = ssh("s");
    shell.inherit.resolution = true;
    shell.inherit.colors = true;
    for kids in [vec![own], vec![shell], vec![]] {
        let p = run(vec![displaying(
            folder("F", kids),
            "SmartSize",
            "Colors256",
        )]);
        let f = &children(&p.folder)[0];
        assert_eq!(
            (f.settings.rdp_resolution, f.settings.rdp_color_depth),
            (None, None)
        );
        assert!(!p.report.partial.iter().any(|l| l.path == "F"));
    }
}

#[test]
fn display_inheritance_passes_through_an_inheriting_folder() {
    let mut mid = folder("M", vec![rdp_inheriting_display()]);
    mid.inherit.resolution = true;
    mid.inherit.colors = true;
    let p = run(vec![displaying(
        folder("F", vec![mid]),
        "FitToWindow",
        "Colors24Bit",
    )]);
    let f = &children(&p.folder)[0];
    assert_eq!(f.settings.rdp_color_depth, Some(24));
    assert_eq!(children(f)[0].settings.rdp_color_depth, None);
}

#[test]
fn an_inherited_unsupported_folder_value_is_reported_on_the_folder() {
    let p = run(vec![displaying(
        folder("F", vec![rdp_inheriting_display()]),
        "SmartSize",
        "Colors256",
    )]);
    for needle in ["resolution \"SmartSize\"", "colour depth \"Colors256\""] {
        assert!(find(&p.report.partial, "F", needle).is_some(), "{needle}");
    }
}

#[test]
fn putty_session_other_than_default_is_partly_mapped() {
    let mut a = ssh("a");
    a.putty_session = "My Session".to_owned();
    let mut b = ssh("b");
    b.putty_session = "Default Settings".to_owned();
    let p = run(vec![a, b, ssh("c")]);
    assert_eq!(p.report.counts.partial, 1);
    assert_eq!(p.report.partial[0].path, "a");
    assert!(p.report.partial[0].text.contains("My Session"));
}

#[test]
fn rdp_display_settings_are_one_aggregate_line() {
    let p = run(vec![
        conn("r1", "RDP", "h1"),
        conn("r2", "RDP", "h2"),
        conn("r3", "RDP", "h3"),
        ssh("s"),
    ]);
    assert_eq!(p.report.counts.partial, 1);
    assert!(p.report.partial[0].text.contains("3 RDP connections"));
    let none = run(vec![ssh("s")]);
    assert_eq!(none.report.counts.partial, 0);
}

fn find<'a>(lines: &'a [ReportLine], path: &str, needle: &str) -> Option<&'a str> {
    lines
        .iter()
        .find(|l| l.path == path && l.text.contains(needle))
        .map(|l| l.text.as_str())
}

const NO_PASSWORD: &str = "has no password of its own";
const NO_USERNAME: &str = "has no username of its own";

#[test]
fn empty_own_password_names_the_nearest_folder_with_a_credential() {
    // Outer sets credential and username; Inner sets nothing; the node sits below both.
    let inner = inheriting(folder("Inner", vec![ssh("db")]));
    let outer = pw(folder("Outer", vec![inner]), "admin", "", "folder-pw");
    let p = run(vec![outer]);
    let lines = &p.report.partial;
    let pw_line = find(lines, "Outer / Inner / db", NO_PASSWORD).expect("password line");
    assert!(pw_line.contains("folder \"Outer\""), "{pw_line}");
    let user_line = find(lines, "Outer / Inner / db", NO_USERNAME).expect("username line");
    assert!(user_line.contains("folder \"Outer\""), "{user_line}");
    // Inner inherits everything, so it has nothing to report itself.
    assert!(find(lines, "Outer / Inner", "has no").is_none());
}

#[test]
fn an_inner_folder_that_sets_its_own_credential_is_the_one_named() {
    let inner = pw(folder("Inner", vec![ssh("db")]), "svc", "", "inner-pw");
    let outer = pw(folder("Outer", vec![inner]), "admin", "", "outer-pw");
    let p = run(vec![outer]);
    let lines = &p.report.partial;
    let pw_line = find(lines, "Outer / Inner / db", NO_PASSWORD).expect("password line");
    assert!(pw_line.contains("folder \"Inner\""), "{pw_line}");
    let user_line = find(lines, "Outer / Inner / db", NO_USERNAME).expect("username line");
    assert!(user_line.contains("folder \"Inner\""), "{user_line}");
    // Inner itself has no password-less own value: it has both.
    assert!(find(lines, "Outer / Inner", "has no").is_none());
}

fn check_against_core(
    raw: &RawNode,
    node: &Node,
    path: &str,
    tree: &Tree,
    lines: &[ReportLine],
    seen: &mut usize,
) {
    let r = tree.resolve_node(node.id).unwrap();
    let own_empty_pw = !raw.inherit.password && raw.password.is_none() && !raw.password_error;
    let expected_pw = match (&r.credential.source, own_empty_pw) {
        (Source::Folder { name, .. }, true) => Some(name.clone()),
        _ => None,
    };
    let own_empty_user = !raw.inherit.username && raw.username.is_empty();
    let expected_user = match (&r.username.source, own_empty_user) {
        (Source::Folder { name, .. }, true) => Some(name.clone()),
        _ => None,
    };
    for (needle, expected) in [(NO_PASSWORD, expected_pw), (NO_USERNAME, expected_user)] {
        let got = find(lines, path, needle);
        match expected {
            Some(folder) => {
                *seen += 1;
                let text = got.unwrap_or_else(|| panic!("missing line for {path}: {needle}"));
                assert!(
                    text.contains(&format!("folder \"{folder}\"")),
                    "{path}: {text}"
                );
            }
            None => assert!(got.is_none(), "unexpected line for {path}: {got:?}"),
        }
    }
    for (rc, nc) in raw.children.iter().zip(children_of(node)) {
        check_against_core(rc, nc, &format!("{path} / {}", nc.name), tree, lines, seen);
    }
}

fn children_of(n: &Node) -> &[Node] {
    match &n.kind {
        NodeKind::Folder { children } => children,
        NodeKind::Connection { .. } => &[],
    }
}

#[test]
fn inherit_lines_agree_with_core_resolution() {
    let mut n5 = pw(ssh("n5"), "", "", "own");
    n5.inherit.username = false;
    let b_folder = {
        let mut b = folder("B", vec![ssh("n4"), n5]);
        b.username = "bee".to_owned();
        b
    };
    let a = inheriting(folder(
        "A",
        vec![
            ssh("n1"),
            inheriting(ssh("n2")),
            pw(ssh("n3"), "u", "", "p"),
        ],
    ));
    let d = inheriting(folder("D", vec![ssh("n7")]));
    let c = pw(folder("C", vec![ssh("n6"), d]), "cee", "", "cpw");
    let outer = pw(folder("Outer", vec![a, b_folder, c]), "admin", "", "opw");
    let nodes = vec![outer, ssh("n8"), folder("Plain", vec![ssh("n9")])];
    let p = run(nodes.clone());
    let tree = Tree::from_children(vec![p.folder.clone()]);
    let mut seen = 0;
    for (rc, nc) in nodes.iter().zip(children_of(&p.folder)) {
        check_against_core(rc, nc, &nc.name, &tree, &p.report.partial, &mut seen);
    }
    // The sample really exercises the lines (not a vacuous pass).
    assert!(seen >= 8, "only {seen} inherit lines were compared");
}

#[test]
fn undecryptable_password_gets_no_inherit_line() {
    let mut c = ssh("db");
    c.password_error = true;
    let prod = pw(folder("Prod", vec![c]), "admin", "", "folder-pw");
    let p = run(vec![prod]);
    assert!(find(&p.report.partial, "Prod / db", NO_PASSWORD).is_none());
    assert_eq!(p.report.counts.problems, 1);
}

#[test]
fn entry_name_comes_from_the_node_name_even_with_a_slash_in_it() {
    let mut n = pw(ssh("a / b"), "", "", "x");
    n.inherit.username = true;
    let p = run(vec![folder("F", vec![n])]);
    assert_eq!(p.entries[0].entry.name, "a / b");
}

#[test]
fn report_lines_are_cut_to_200_characters() {
    let long = "é".repeat(10_000);
    let mut host_less = conn(&long, "SSH2", "");
    host_less.inherit.password = false;
    let outer = pw(
        folder(&long, vec![host_less, ssh("kid")]),
        "admin",
        "",
        "pw",
    );
    let p = run(vec![outer]);
    let all: Vec<&ReportLine> = p
        .report
        .problems
        .iter()
        .chain(&p.report.partial)
        .chain(&p.report.skipped)
        .collect();
    assert!(!all.is_empty());
    for l in all {
        assert!(l.path.chars().count() <= 200 && l.text.chars().count() <= 200);
    }
    let first = &p.report.problems[0];
    assert!(first.path.ends_with('…'));
    // The partial list names the long folder in its text.
    let named = p
        .report
        .partial
        .iter()
        .find(|l| l.text.contains("folder \""))
        .unwrap();
    assert_eq!(named.text.chars().count(), 200);
}

#[test]
fn many_entries_with_one_username_are_numbered_in_linear_time() {
    const N: usize = 20_000;
    let nodes: Vec<RawNode> = (0..N)
        .map(|i| pw(ssh(&format!("n{i}")), "root", "", &format!("pw-{i}")))
        .collect();
    let started = std::time::Instant::now();
    let p = run(nodes);
    let elapsed = started.elapsed();
    assert_eq!(p.entries.len(), N);
    assert_eq!(p.entries[0].entry.name, "root");
    assert_eq!(p.entries[N - 1].entry.name, format!("root ({N})"));
    // Quadratic numbering needs roughly N^2/2 = 2e8 name lookups here (tens of seconds in a debug
    // build); the linear version takes well under a second. The generous bound only catches the
    // quadratic shape, not machine speed.
    assert!(
        elapsed < std::time::Duration::from_secs(5),
        "took {elapsed:?}"
    );
}

#[test]
fn lists_are_capped_at_200_with_exact_counts() {
    let nodes: Vec<RawNode> = (0..250)
        .map(|i| conn(&format!("v{i}"), "VNC", "h"))
        .collect();
    let p = run(nodes);
    assert_eq!(p.report.counts.skipped, 250);
    assert_eq!(p.report.skipped.len(), 201);
    assert_eq!(p.report.skipped[200].text, "and 50 more");
    assert_eq!(p.report.skipped[200].path, "");
}

#[test]
fn report_serialises_without_any_password() {
    let sentinel = "SENTINEL-PASSWORD-123";
    let mut bad = pw(ssh("a"), "root", "CORP", sentinel);
    bad.putty_session = "x".to_owned();
    bad.port = Some(0);
    let mut u = ssh("b");
    u.password_error = true;
    let p = run(vec![bad, u, conn("v", "VNC", "h")]);
    assert_eq!(password_of(&p.entries[0]), sentinel);
    let json = serde_json::to_string(&p.report).unwrap();
    assert!(!json.contains(sentinel));
    assert!(json.contains("\"sharedCredentials\""));
    assert!(!format!("{:?}", p.report).contains(sentinel));
}

// ---- fixture ---------------------------------------------------------------

#[test]
fn default_key_fixture_maps_end_to_end() {
    let d = read(DEFAULT_KEY_XML, None).unwrap();
    let p = plan(&d, TODAY, &[]);
    let tree = Tree::from_children(vec![p.folder.clone()]);
    let servers = &children(&p.folder)[0];
    assert_eq!(servers.name, "Servers");
    // Every credential reference points at a planned entry.
    let ids: HashSet<_> = p.entries.iter().map(|e| e.id).collect();
    fn refs(n: &Node, out: &mut Vec<uuid::Uuid>) {
        out.extend(n.settings.credential);
        if let NodeKind::Folder { children } = &n.kind {
            children.iter().for_each(|c| refs(c, out));
        }
    }
    let mut used = Vec::new();
    refs(&p.folder, &mut used);
    assert!(!used.is_empty());
    assert!(used.iter().all(|u| ids.contains(u)));
    assert!(tree.get(servers.id).is_some());
    assert_eq!(p.report.counts.credentials, p.entries.len());
}

// ---- password problem line, import without passwords -------------------------------------------

#[test]
fn undecryptable_password_under_a_folder_credential_does_not_claim_to_be_imported_without_one() {
    let mut c = ssh("db");
    c.password_error = true;
    let prod = pw(folder("Prod", vec![c]), "admin", "", "folder-pw");
    let p = run(vec![prod]);
    let line = &p.report.problems[0];
    assert_eq!(line.path, "Prod / db");
    assert!(
        line.text.contains("folder \"Prod\""),
        "the node inherits the folder's credential: {}",
        line.text
    );
    assert!(!line.text.contains("imported without one"), "{}", line.text);
    // and without any folder credential the plain wording stays
    let mut alone = ssh("db");
    alone.password_error = true;
    let p = run(vec![alone]);
    assert!(p.report.problems[0].text.contains("imported without one"));
}

#[test]
fn the_report_without_passwords_matches_what_the_import_then_does() {
    // Prod sets a credential (reference 1); web has its own password (reference 2); empty
    // inherits it; broken has an undecryptable password under Prod.
    let empty = ssh("empty");
    let mut broken = ssh("broken");
    broken.password_error = true;
    let web = pw(ssh("web"), "root", "", "web-pw");
    let prod = pw(
        folder("Prod", vec![empty, broken, web]),
        "admin",
        "",
        "folder-pw",
    );
    let p = run(vec![prod]);

    // with passwords: the inherit line and the "now uses" problem line
    assert!(find(&p.report.partial, "Prod / empty", "now uses the credential").is_some());
    assert_eq!(p.report.counts.credentials, 2);

    let bare = &p.report_without_passwords;
    assert_eq!(bare.counts.credentials, 0);
    assert_eq!(bare.counts.shared_credentials, 0);
    assert!(
        bare.partial
            .iter()
            .all(|l| !l.text.contains("now uses the credential")),
        "{:?}",
        bare.partial
    );
    let left_out = bare
        .partial
        .iter()
        .find(|l| l.text.contains("left out"))
        .expect("the references line");
    assert!(
        left_out.text.starts_with("2 stored password references"),
        "{}",
        left_out.text
    );
    assert_eq!(bare.counts.partial, bare.partial.len());
    // the undecryptable password now really is imported without one
    assert_eq!(bare.problems.len(), 1);
    assert!(bare.problems[0].text.contains("imported without one"));
    // lines that stay true are the same
    assert_eq!(bare.skipped, p.report.skipped);
}

#[test]
fn the_references_line_counts_before_the_cap_and_is_never_cut() {
    let mut nodes: Vec<RawNode> = (0..250)
        .map(|i| {
            let mut n = ssh(&format!("c{i}"));
            n.putty_session = "custom".to_owned();
            n
        })
        .collect();
    nodes.push(pw(ssh("with-password"), "root", "", "pw"));
    let p = run(nodes);
    let bare = &p.report_without_passwords;
    // 250 PuTTY lines + the references line, capped to 200 and "and N more"
    assert_eq!(bare.counts.partial, 251);
    assert_eq!(bare.partial.len(), 201);
    assert!(
        bare.partial[0]
            .text
            .contains("1 stored password reference ")
    );
    assert_eq!(bare.partial[200].text, "and 51 more");
}

// ---- long strings (security review H2): cost must not scale with name length x node count ----

use std::time::{Duration, Instant};

/// Debug build; the real cost after the fix is a few milliseconds.
const PLAN_WITHIN: Duration = Duration::from_secs(2);

fn timed_plan(nodes: Vec<RawNode>) -> (ImportPlan, Duration) {
    let start = Instant::now();
    let p = run(nodes);
    (p, start.elapsed())
}

#[test]
fn a_huge_folder_name_is_not_copied_into_every_report_line() {
    // review input A, scaled down: a container named with 2 MB and 10 000 unsupported children
    // (16 MB x 10 000 took 40 s; the work was name length x node count)
    let kids: Vec<RawNode> = (0..10_000).map(|_| conn("x", "X", "h")).collect();
    let (p, took) = timed_plan(vec![folder(&"N".repeat(2_000_000), kids)]);
    assert!(took < PLAN_WITHIN, "took {took:?}");
    assert_eq!(p.report.counts.skipped, 10_000);
    // the lines are still clipped, and the path still starts with the folder's name
    let line = &p.report.skipped[0];
    assert_eq!(line.path.chars().count(), 200);
    assert!(line.path.starts_with("NNN") && line.path.ends_with('…'));
}

#[test]
fn a_huge_credential_folder_name_is_not_cloned_per_child_folder_or_per_line() {
    // review input B, scaled down: a credential folder with a 2 MB name, 2 000 child folders and a
    // connection below each that inherits the credential ("now uses the credential of folder ...")
    let kids: Vec<RawNode> = (0..2_000)
        .map(|_| folder("sub", vec![ssh("leaf")]))
        .collect();
    let top = pw(
        folder(&"N".repeat(2_000_000), kids),
        "u",
        "",
        "secret-for-the-test",
    );
    let (p, took) = timed_plan(vec![top]);
    assert!(took < PLAN_WITHIN, "took {took:?}");
    // password and username line for each of the 2 000 folders and 2 000 connections
    assert_eq!(p.report.counts.partial, 8_000);
    // the shown text is the first 200 characters, ellipsis when cut
    let line = &p.report.partial[0];
    assert_eq!(line.text.chars().count(), 200);
}

#[test]
fn short_names_give_the_same_report_lines_as_before() {
    let p = run(vec![pw(
        folder(
            "Prod",
            vec![folder("Sub", vec![ssh("db")]), conn("old", "VNC", "h")],
        ),
        "u",
        "",
        "pw",
    )]);
    let partial: Vec<(&str, &str)> = p
        .report
        .partial
        .iter()
        .map(|l| (l.path.as_str(), l.text.as_str()))
        .collect();
    let pw_line =
        "has no password of its own in mRemoteNG; it now uses the credential of folder \"Prod\"";
    let user_line =
        "has no username of its own in mRemoteNG; it now uses the username of folder \"Prod\"";
    assert_eq!(
        partial,
        [
            ("Prod / Sub", pw_line),
            ("Prod / Sub", user_line),
            ("Prod / Sub / db", pw_line),
            ("Prod / Sub / db", user_line),
        ]
    );
    assert_eq!(p.report.skipped[0].path, "Prod / old");
    assert_eq!(p.report.skipped[0].text, "protocol VNC is not supported");
}

#[test]
fn cut_values_are_reported_once_on_their_node() {
    let mut n = ssh("a");
    n.clipped.name = true;
    n.clipped.description = true;
    let mut h = conn("b", "SSH2", "");
    h.clipped.hostname = true;
    let mut v = conn("c", "SSH2", "host.example");
    v.clipped.protocol = true;
    let p = run(vec![folder("F", vec![n, h, v])]);
    let lines = |l: &[ReportLine]| -> Vec<(String, String)> {
        l.iter().map(|l| (l.path.clone(), l.text.clone())).collect()
    };
    assert_eq!(
        lines(&p.report.partial),
        [
            (
                "F / a".to_owned(),
                "its name was longer than 256 characters and was shortened to 256".to_owned()
            ),
            (
                "F / a".to_owned(),
                "its description was longer than 4096 characters and was shortened to 4096"
                    .to_owned()
            ),
        ]
    );
    // a dropped host is one problem line (not also "has no host"); a cut protocol is never
    // taken for SSH2, even when what is left of it reads like one
    assert_eq!(
        lines(&p.report.problems),
        [(
            "F / b".to_owned(),
            "its host is longer than 256 characters; imported with an empty host".to_owned()
        )]
    );
    assert_eq!(p.report.skipped.len(), 1);
    assert_eq!(p.report.skipped[0].path, "F / c");
    assert!(p.report.skipped[0].text.ends_with("… is not supported"));
}

fn rdp_with(resolution: &str, colors: &str) -> RawNode {
    let mut n = conn("r", "RDP", "h");
    n.resolution = resolution.to_owned();
    n.colors = colors.to_owned();
    n
}

fn settings_of(plan: &ImportPlan) -> fernjo_core::Settings {
    children(&plan.folder)[0].settings.clone()
}

#[test]
fn colors_map_to_color_depth() {
    for (text, depth) in [
        ("Colors16Bit", 16),
        ("Colors24Bit", 24),
        ("Colors32Bit", 32),
    ] {
        let p = run(vec![rdp_with("", text)]);
        assert_eq!(settings_of(&p).rdp_color_depth, Some(depth), "{text}");
    }
}

#[test]
fn fit_to_window_maps_to_fit() {
    for text in ["FitToWindow", "Fullscreen"] {
        let p = run(vec![rdp_with(text, "")]);
        assert_eq!(
            settings_of(&p).rdp_resolution,
            Some(RdpResolution::Fit),
            "{text}"
        );
    }
}

#[test]
fn fixed_resolution_maps_to_width_and_height() {
    let p = run(vec![rdp_with("Res1920x1080", "")]);
    assert_eq!(
        settings_of(&p).rdp_resolution,
        Some(RdpResolution::Fixed {
            width: 1920,
            height: 1080
        })
    );
    let p = run(vec![rdp_with("Res640x480", "")]);
    assert_eq!(
        settings_of(&p).rdp_resolution,
        Some(RdpResolution::Fixed {
            width: 640,
            height: 480
        })
    );
}

#[test]
fn unknown_resolution_is_unset_and_reported() {
    for text in [
        "SmartSize",
        "Banana",
        "Res100x100",
        "Res1920x",
        "Res99999x1080",
    ] {
        let p = run(vec![rdp_with(text, "Colors256")]);
        let s = settings_of(&p);
        assert_eq!(s.rdp_resolution, None, "{text}");
        assert_eq!(s.rdp_color_depth, None, "Colors256");
        let lines: Vec<&str> = p.report.partial.iter().map(|l| l.text.as_str()).collect();
        assert!(
            lines
                .iter()
                .any(|l| l.contains("resolution") && l.contains("not carried over")),
            "{text}: {lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|l| l.contains("colour depth") && l.contains("not carried over")),
            "{text}: {lines:?}"
        );
    }
    // an empty value (an old file without the attribute) is simply unset, nothing to report
    let p = run(vec![rdp_with("", "")]);
    assert_eq!(settings_of(&p).rdp_resolution, None);
    assert!(
        p.report
            .partial
            .iter()
            .all(|l| !l.text.contains("its resolution")),
        "{:?}",
        p.report.partial
    );
}

#[test]
fn an_inherited_resolution_or_colour_depth_is_left_unset() {
    let p = run(vec![inheriting(rdp_with("Res1920x1080", "Colors32Bit"))]);
    let s = settings_of(&p);
    assert_eq!(s.rdp_resolution, None);
    assert_eq!(s.rdp_color_depth, None);
    assert!(
        p.report
            .partial
            .iter()
            .all(|l| !l.text.contains("its resolution")),
        "{:?}",
        p.report.partial
    );
}

#[test]
fn ssh_connections_get_no_rdp_settings() {
    let mut s = ssh("s");
    s.resolution = "Res1920x1080".to_owned();
    s.colors = "Colors16Bit".to_owned();
    let p = run(vec![s]);
    let settings = settings_of(&p);
    assert_eq!(settings.rdp_resolution, None);
    assert_eq!(settings.rdp_color_depth, None);
    assert_eq!(p.report.counts.partial, 0);
    // folders carry no display settings either
    let mut f = folder("f", vec![]);
    f.resolution = "FitToWindow".to_owned();
    f.colors = "Colors32Bit".to_owned();
    let p = run(vec![f]);
    assert_eq!(children(&p.folder)[0].settings.rdp_resolution, None);
    assert_eq!(children(&p.folder)[0].settings.rdp_color_depth, None);
}
