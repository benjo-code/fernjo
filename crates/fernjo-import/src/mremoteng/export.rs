//! Mapping the connection tree to an export plan: what each node of the mRemoteNG file will say,
//! plus the report of what cannot be carried over. Pure and synchronous; encrypting and writing
//! the XML is a later step.
//!
//! The values are the ones fernjo would use when connecting. Inherited settings are carried down
//! while descending, which gives the same answer as `fernjo_core::resolve` (a test cross-checks
//! both) without copying a folder's name, and without cleaning its values again, for every node
//! below it.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use fernjo_core::{
    CredentialId, DEFAULT_RDP_PORT, DEFAULT_SSH_PORT, Field, Node, NodeId, NodeKind, Protocol,
    RdpResolution, Settings, Source, Tree, is_valid_domain,
};
use secrecy::{ExposeSecret, SecretString};

use super::crypto::usable_password;
use super::file::{
    Inherit, MAX_DEPTH, MAX_DESCRIPTION_CHARS, MAX_FILE_BYTES, MAX_HOST_CHARS, MAX_IDENTITY_CHARS,
    MAX_NAME_CHARS, MAX_PASSWORD_CHARS, MAX_PBKDF2_ITERATIONS,
};
use super::map::{display, path};
use super::write::MIN_NODE_BYTES;
use crate::limits::clean_for_xml;
use crate::report::{Counts, MAX_LINES, Report, ReportLine, cap_counted};

/// `KdfIterations` of a file with passwords.
pub const EXPORT_ITERATIONS: u32 = 10_000;
/// `KdfIterations` of a file without passwords (mRemoteNG's own default).
pub const DEFAULT_KEY_ITERATIONS: u32 = 1000;
/// Shortest master password, in Unicode characters.
pub const MIN_MASTER_PASSWORD_CHARS: usize = 12;
/// Most stored passwords of one file: the reader's iteration budget, one key check included.
pub const MAX_EXPORT_PASSWORDS: usize =
    (MAX_PBKDF2_ITERATIONS / EXPORT_ITERATIONS as u64) as usize - 1;
/// Deepest level of a node in the file (a top node is level 1): the reader's nesting limit.
pub const MAX_EXPORT_DEPTH: usize = MAX_DEPTH;

const FIT: &str = "FitToWindow";
const DEFAULT_COLORS: &str = "Colors32Bit";
/// The fixed sizes mRemoteNG has a name (`ResWxH`) for.
const NAMED_SIZES: [(u16, u16); 17] = [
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

const CREDENTIAL_LEFT_OUT: &str =
    "its credential is not in the file; a username or domain stored only there is missing";
const KEY_WITHOUT_PASSWORD: &str =
    "uses a private key, which mRemoteNG has no place for; it has no password in the file";
const MISSING_WITHOUT_PASSWORD: &str =
    "its stored credential no longer exists; it has no password in the file";
const EMPTY_WITHOUT_PASSWORD: &str = "its stored password is empty; it has no password in the file";

/// What a vault entry holds, as far as the export needs it.
pub enum CredentialSecret {
    Password(SecretString),
    /// The key itself is never exported, so it is not passed in.
    PrivateKey,
}

/// The vault data of one referenced credential.
pub struct ExportCredential {
    pub username: Option<String>,
    pub domain: Option<String>,
    pub secret: CredentialSecret,
}

/// The referenced credentials that exist; an id that is missing here is a dangling reference.
pub type ExportCredentials = HashMap<CredentialId, ExportCredential>;

/// One `Node` element of the file. Strings are cleaned and ready to be escaped.
#[derive(Debug)]
pub struct ExportNode {
    pub id: NodeId,
    pub is_folder: bool,
    pub protocol: Protocol,
    pub name: String,
    pub description: String,
    pub hostname: String,
    pub port: u16,
    pub username: String,
    pub domain: String,
    /// `FitToWindow` or `ResWxH`.
    pub resolution: String,
    /// `Colors16Bit`, `Colors24Bit` or `Colors32Bit`.
    pub colors: &'static str,
    /// Only on a node that sets a credential with a non-empty password itself.
    pub password: Option<SecretString>,
    pub inherit: Inherit,
    pub children: Vec<ExportNode>,
}

/// Everything the writer needs, and the report.
#[derive(Debug)]
pub struct ExportPlan {
    pub nodes: Vec<ExportNode>,
    pub report: Report,
    /// Number of nodes that carry a password.
    pub passwords: usize,
}

/// Why nothing is exported. No variant carries a secret.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ExportError {
    #[error("the folder to export does not exist")]
    NoSuchFolder,
    #[error(
        "folders and connections are nested more than {MAX_EXPORT_DEPTH} levels deep, more than fernjo reads back; export a folder instead"
    )]
    TooDeep,
    #[error(
        "the file would store {0} passwords, more than the {MAX_EXPORT_PASSWORDS} fernjo reads back; export a folder instead"
    )]
    TooManyPasswords(usize),
    #[error(
        "the file would be larger than {mib} MiB, more than fernjo reads back; export a folder instead",
        mib = MAX_FILE_BYTES / (1024 * 1024)
    )]
    TooLarge,
    #[error("the master password needs at least {MIN_MASTER_PASSWORD_CHARS} characters")]
    MasterPasswordTooShort,
    #[error(
        "mRemoteNG cannot use a character of this master password (such as €); use letters like a, ä or ß, digits and punctuation"
    )]
    MasterPasswordCharacter,
    #[error("exporting passwords needs a master password")]
    MasterPasswordMissing,
    #[error("the file could not be encrypted")]
    Encryption,
}

impl ExportError {
    /// The stable error code.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NoSuchFolder => "export_no_such_folder",
            Self::TooDeep => "export_too_deep",
            Self::TooManyPasswords(_) => "export_too_many_passwords",
            Self::TooLarge => "export_too_large",
            Self::MasterPasswordTooShort => "master_password_too_short",
            Self::MasterPasswordCharacter => "master_password_unsupported_character",
            Self::MasterPasswordMissing => "export_master_password_missing",
            Self::Encryption => "export_failed",
        }
    }
}

/// Checks the master password as typed (no trimming, no normalisation).
///
/// # Errors
/// `MasterPasswordTooShort`, or `MasterPasswordCharacter` for a character mRemoteNG cannot use.
pub fn check_master(password: &SecretString) -> Result<(), ExportError> {
    if password.expose_secret().chars().count() < MIN_MASTER_PASSWORD_CHARS {
        return Err(ExportError::MasterPasswordTooShort);
    }
    if !usable_password(password) {
        return Err(ExportError::MasterPasswordCharacter);
    }
    Ok(())
}

/// The credentials the export of `folder` (`None` = the whole tree) needs, each once, in tree
/// order: the chosen folder's effective one and every one set on a node in scope.
///
/// # Errors
/// `NoSuchFolder`.
pub fn referenced_credentials(
    tree: &Tree,
    folder: Option<NodeId>,
) -> Result<Vec<CredentialId>, ExportError> {
    let top = scope(tree, folder)?;
    let mut stack: Vec<(&Node, Option<CredentialId>)> = top
        .nodes
        .iter()
        .rev()
        .map(|node| (node, top.own(node).credential))
        .collect();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    while let Some((node, credential)) = stack.pop() {
        if let Some(id) = credential
            && seen.insert(id)
        {
            out.push(id);
        }
        if let NodeKind::Folder { children } = &node.kind {
            stack.extend(children.iter().rev().map(|c| (c, c.settings.credential)));
        }
    }
    Ok(out)
}

/// Builds the plan for `folder` (`None` = the whole tree). `credentials` is `None` for an export
/// without passwords: the vault data is not used then.
///
/// # Errors
/// `NoSuchFolder`, `TooDeep`, `TooManyPasswords`, or `TooLarge` when the least the nodes and their
/// text take would not fit into a file fernjo reads. A plan that is returned may still be too large
/// to write.
pub fn plan(
    tree: &Tree,
    folder: Option<NodeId>,
    credentials: Option<&ExportCredentials>,
) -> Result<ExportPlan, ExportError> {
    let top = scope(tree, folder)?;
    let mut planner = Planner::new(credentials);
    planner.no_ssh_takes = top.no_ssh_takes;
    let mut trail = Vec::new();
    // never sized by the tree: `take` refuses long before all of a huge one is planned
    let mut nodes = Vec::new();
    for node in top.nodes {
        let own = top.own(node);
        let (mut written, _) =
            planner.node(node, own, &Effective::default(), &Parent::TOP, &mut trail)?;
        inherit_port(&mut written, own, None);
        nodes.push(written);
    }
    if planner.passwords > MAX_EXPORT_PASSWORDS {
        return Err(ExportError::TooManyPasswords(planner.passwords));
    }
    let passwords = planner.passwords;
    Ok(ExportPlan {
        nodes,
        report: planner.finish(),
        passwords,
    })
}

/// The top nodes of the export.
struct Scope<'a> {
    nodes: &'a [Node],
    /// For a chosen folder (the only node then): its own settings and everything it inherits, an
    /// inherited credential only when a connection below is in effect using it.
    chosen: Option<Settings>,
    /// A credential from above the chosen folder that no SSH connection below takes: if it is a
    /// private key, nothing exported uses its user name.
    no_ssh_takes: Option<CredentialId>,
}

impl Scope<'_> {
    /// The settings a top node counts as having set itself.
    fn own<'s>(&'s self, node: &'s Node) -> &'s Settings {
        self.chosen.as_ref().unwrap_or(&node.settings)
    }
}

fn scope(tree: &Tree, folder: Option<NodeId>) -> Result<Scope<'_>, ExportError> {
    let Some(id) = folder else {
        return Ok(Scope {
            nodes: tree.children(),
            chosen: None,
            no_ssh_takes: None,
        });
    };
    let node = tree
        .get(id)
        .filter(|n| matches!(n.kind, NodeKind::Folder { .. }))
        .ok_or(ExportError::NoSuchFolder)?;
    let r = tree
        .resolve_node(id)
        .map_err(|_| ExportError::NoSuchFolder)?;
    /// A value set on the node or above it; the built-in defaults count as unset.
    fn set<T>(field: Field<T>) -> Option<T> {
        match field.source {
            Source::Default => None,
            Source::Local | Source::Folder { .. } => field.effective,
        }
    }
    // A credential from above is a secret of a folder that is not exported: it goes along only
    // when something exported connects with it.
    let from_above = matches!(r.credential.source, Source::Folder { .. });
    let credential = set(r.credential).filter(|_| !from_above || inherited_by(node, |_| true));
    let no_ssh_takes =
        credential.filter(|_| from_above && !inherited_by(node, |p| p == Protocol::Ssh));
    let settings = Settings {
        username: set(r.username),
        port: set(r.port),
        keepalive_secs: set(r.keepalive_secs),
        credential,
        domain: set(r.domain),
        rdp_resolution: set(r.rdp_resolution),
        rdp_color_depth: set(r.rdp_color_depth),
        rdp_clipboard: set(r.rdp_clipboard),
    };
    Ok(Scope {
        nodes: std::slice::from_ref(node),
        chosen: Some(settings),
        no_ssh_takes,
    })
}

/// Whether a connection of a wanted protocol below `folder` takes the credential in effect on
/// it: neither the connection nor a folder between them sets one of its own.
fn inherited_by(folder: &Node, wanted: impl Fn(Protocol) -> bool) -> bool {
    let mut stack = vec![folder];
    while let Some(node) = stack.pop() {
        match &node.kind {
            NodeKind::Folder { children } => stack.extend(
                children
                    .iter()
                    .filter(|child| child.settings.credential.is_none()),
            ),
            NodeKind::Connection { protocol, .. } if wanted(*protocol) => return true,
            NodeKind::Connection { .. } => {}
        }
    }
    false
}

fn default_port(protocol: Protocol) -> u16 {
    match protocol {
        Protocol::Ssh => DEFAULT_SSH_PORT,
        Protocol::Rdp => DEFAULT_RDP_PORT,
    }
}

/// Sets `InheritPort`, which can only be decided once the parent's port is known (a folder's
/// depends on what is below it). `parent` is `None` for a top node, whose parent counts as having
/// the node's own default port.
fn inherit_port(node: &mut ExportNode, own: &Settings, parent: Option<u16>) {
    node.inherit.port =
        own.port.is_none() && node.port == parent.unwrap_or_else(|| default_port(node.protocol));
}

/// A string as it goes into the file, and what the report has to say about it.
struct Text {
    text: String,
    /// Characters that cannot be written were removed.
    removed: bool,
    /// Longer than the reader takes.
    long: bool,
}

impl Text {
    fn new(raw: &str, max_chars: usize, keep_newlines: bool) -> Self {
        let text = clean_for_xml(raw, keep_newlines);
        Self {
            removed: text.len() != raw.len(),
            long: text.chars().nth(max_chars).is_some(),
            text,
        }
    }

    /// A user name or domain: trimmed, and `None` when blank (unset). What is blank only after
    /// removing characters is kept, as an empty string: the setting is there, but says nothing.
    fn value(raw: &str) -> Option<Rc<Self>> {
        let raw = raw.trim();
        (!raw.is_empty()).then(|| {
            let mut value = Self::new(raw, MAX_IDENTITY_CHARS, false);
            // removed characters can leave white space at the ends
            if value.text.trim().len() < value.text.len() {
                value.text = value.text.trim().to_owned();
                value.long = value.text.chars().nth(MAX_IDENTITY_CHARS).is_some();
            }
            Rc::new(value)
        })
    }
}

/// The nearest value of each inheritable setting at a node. A blank text setting still hides the
/// values above it, as it does when connecting.
#[derive(Default)]
struct Effective {
    username: Option<Rc<Text>>,
    domain: Option<Rc<Text>>,
    port: Option<u16>,
    resolution: Option<RdpResolution>,
    color_depth: Option<u8>,
    credential: Option<CredentialId>,
}

impl Effective {
    /// The values at a node with the settings `own` below `self`.
    fn with(&self, own: &Settings) -> Self {
        let text = |own: &Option<String>, above: &Option<Rc<Text>>| match own {
            Some(value) => Text::value(value),
            None => above.clone(),
        };
        Self {
            username: text(&own.username, &self.username),
            domain: text(&own.domain, &self.domain),
            port: own.port.or(self.port),
            resolution: own.rdp_resolution.or(self.resolution),
            color_depth: own.rdp_color_depth.or(self.color_depth),
            credential: own.credential.or(self.credential),
        }
    }
}

/// What the parent of a node has written, to decide the inherit flags and the report.
struct Parent<'a> {
    username: &'a str,
    domain: &'a str,
    resolution: &'a str,
    colors: &'static str,
    /// Some folder above writes a user name, a domain, a password.
    username_above: bool,
    domain_above: bool,
    password_above: bool,
    /// The credential in effect at the parent has its password in the file.
    password_in_effect: bool,
}

impl Parent<'static> {
    /// Above the top level everything counts as unset.
    const TOP: Self = Self {
        username: "",
        domain: "",
        resolution: FIT,
        colors: DEFAULT_COLORS,
        username_above: false,
        domain_above: false,
        password_above: false,
        password_in_effect: false,
    };
}

/// Which protocols occur among a set of connections.
#[derive(Debug, Clone, Copy, Default)]
struct Protocols {
    ssh: bool,
    rdp: bool,
}

impl Protocols {
    fn of(protocol: Protocol) -> Self {
        Self {
            ssh: protocol == Protocol::Ssh,
            rdp: protocol == Protocol::Rdp,
        }
    }

    fn add(&mut self, other: Self) {
        self.ssh |= other.ssh;
        self.rdp |= other.rdp;
    }

    /// At least one connection, and all of them SSH.
    fn ssh_only(self) -> bool {
        self.ssh && !self.rdp
    }
}

/// The connections of a subtree, for the protocol and port of the folders above.
#[derive(Debug, Clone, Copy, Default)]
struct Below {
    all: Protocols,
    /// Those with no port set on them or on a folder between them and the top of the subtree.
    portless: Protocols,
}

/// The vault data of one entry, prepared once however many nodes use it.
struct Entry<'a> {
    username: Option<Rc<Text>>,
    /// Only of a password entry, and only when it is a valid domain.
    domain: Option<Rc<Text>>,
    secret: &'a CredentialSecret,
}

impl<'a> Entry<'a> {
    fn new(credential: &'a ExportCredential) -> Self {
        let domain = match credential.secret {
            CredentialSecret::Password(_) => credential
                .domain
                .as_deref()
                .map(str::trim)
                .filter(|d| is_valid_domain(d))
                .and_then(Text::value),
            CredentialSecret::PrivateKey => None,
        };
        Self {
            username: credential.username.as_deref().and_then(Text::value),
            domain,
            secret: &credential.secret,
        }
    }
}

/// The report lines of one list as far as the report shows them; the others are only counted, so a
/// tree with several lines per node does not fill the memory.
#[derive(Default)]
struct Lines {
    first: Vec<ReportLine>,
    /// All lines, kept or not.
    total: usize,
}

impl Lines {
    fn push(&mut self, trail: &[String], text: impl Into<String>) {
        self.total += 1;
        if self.first.len() < MAX_LINES {
            self.first.push(ReportLine::new(path(trail), text));
        }
    }
}

struct Planner<'a> {
    with_passwords: bool,
    entries: HashMap<CredentialId, Entry<'a>>,
    counts: Counts,
    passwords: usize,
    /// See [`Scope::no_ssh_takes`].
    no_ssh_takes: Option<CredentialId>,
    /// Nodes that set a credential (what an export without passwords leaves out).
    setters: usize,
    /// Bytes the file will hold at least: the fixed part of each node and its text.
    bytes: usize,
    partial: Lines,
    problems: Lines,
}

impl<'a> Planner<'a> {
    fn new(credentials: Option<&'a ExportCredentials>) -> Self {
        Self {
            with_passwords: credentials.is_some(),
            entries: credentials
                .into_iter()
                .flatten()
                .map(|(id, c)| (*id, Entry::new(c)))
                .collect(),
            counts: Counts::default(),
            passwords: 0,
            no_ssh_takes: None,
            setters: 0,
            bytes: 0,
            partial: Lines::default(),
            problems: Lines::default(),
        }
    }

    fn finish(self) -> Report {
        let mut partial = Vec::new();
        if !self.with_passwords && self.setters > 0 {
            let n = self.setters;
            let s = if n == 1 { "" } else { "s" };
            // first, so the cap never drops it
            partial.push(ReportLine::new(
                "",
                format!("{n} credential reference{s} left out (exported without passwords)"),
            ));
        }
        let partial_total = partial.len() + self.partial.total;
        partial.extend(self.partial.first);
        let mut counts = self.counts;
        counts.credentials = self.passwords;
        counts.partial = partial_total;
        counts.problems = self.problems.total;
        Report {
            counts,
            skipped: Vec::new(),
            partial: cap_counted(partial, partial_total),
            problems: cap_counted(self.problems.first, self.problems.total),
        }
    }

    fn partly(&mut self, trail: &[String], text: impl Into<String>) {
        self.partial.push(trail, text);
    }

    fn problem(&mut self, trail: &[String], text: impl Into<String>) {
        self.problems.push(trail, text);
    }

    /// Counts what the file will hold at least before it is copied into the plan: `MIN_NODE_BYTES`
    /// for each node and the text of its values. More than the reader takes is refused here, which
    /// keeps a huge tree, or a long value that many nodes inherit, from filling the memory.
    fn take(&mut self, bytes: usize) -> Result<(), ExportError> {
        self.bytes = self.bytes.saturating_add(bytes);
        if self.bytes > MAX_FILE_BYTES {
            return Err(ExportError::TooLarge);
        }
        Ok(())
    }

    /// The string of one field of a node, with its report lines.
    fn field(
        &mut self,
        trail: &[String],
        field: &str,
        value: Option<&Text>,
    ) -> Result<String, ExportError> {
        let Some(value) = value else {
            return Ok(String::new());
        };
        self.take(value.text.len())?;
        if value.removed {
            self.problem(
                trail,
                format!("characters that cannot be written were removed from its {field}"),
            );
        }
        if value.long {
            self.too_long(trail, field);
        }
        Ok(value.text.clone())
    }

    fn too_long(&mut self, trail: &[String], field: &str) {
        self.problem(
            trail,
            format!(
                "its {field} is longer than fernjo reads; fernjo would shorten or drop it when importing"
            ),
        );
    }

    /// Plans one node and everything below it. `own` are the settings it counts as having set,
    /// `above` the values it inherits, `trail` the names of the folders above it. The node's
    /// `inherit.port` is left to the caller (see `inherit_port`).
    fn node(
        &mut self,
        node: &Node,
        own: &Settings,
        above: &Effective,
        parent: &Parent<'_>,
        trail: &mut Vec<String>,
    ) -> Result<(ExportNode, Below), ExportError> {
        // checked before descending, so the recursion is bounded
        if trail.len() >= MAX_EXPORT_DEPTH {
            return Err(ExportError::TooDeep);
        }
        let name = Text::new(node.name.trim(), MAX_NAME_CHARS, false);
        trail.push(display(&name.text).to_owned());
        let planned = self.node_in(node, name, own, above, parent, trail);
        trail.pop();
        planned
    }

    fn node_in(
        &mut self,
        node: &Node,
        name: Text,
        own: &Settings,
        above: &Effective,
        parent: &Parent<'_>,
        trail: &mut Vec<String>,
    ) -> Result<(ExportNode, Below), ExportError> {
        self.take(MIN_NODE_BYTES)?;
        let (protocol, host, children) = match &node.kind {
            NodeKind::Folder { children } => (None, None, children.as_slice()),
            NodeKind::Connection { protocol, host } => {
                (Some(*protocol), Some(host.trim()), [].as_slice())
            }
        };
        match protocol {
            None => self.counts.folders += 1,
            Some(Protocol::Ssh) => self.counts.ssh += 1,
            Some(Protocol::Rdp) => self.counts.rdp += 1,
        }
        let here = above.with(own);

        let name = self.field(trail, "name", Some(&name))?;
        let description = Text::new(&node.description, MAX_DESCRIPTION_CHARS, true);
        let description = self.field(trail, "description", Some(&description))?;
        let host = host.map(|h| Text::new(h, MAX_HOST_CHARS, false));
        let hostname = self.field(trail, "host", host.as_ref())?;

        let entry = here.credential.and_then(|id| self.entries.get(&id));
        // fernjo does not read a key entry for RDP, so it supplies nothing there, and a folder
        // does not carry the name of a key from outside the export that no SSH connection takes
        let entry_username = entry
            .filter(|e| {
                matches!(e.secret, CredentialSecret::Password(_))
                    || match protocol {
                        Some(protocol) => protocol != Protocol::Rdp,
                        None => here.credential != self.no_ssh_takes,
                    }
            })
            .and_then(|e| e.username.clone());
        let username = here.username.clone().or(entry_username);
        let domain = entry
            .and_then(|e| e.domain.clone())
            .or_else(|| here.domain.clone());
        let username = self.field(trail, "username", username.as_deref())?;
        let domain = self.field(trail, "domain", domain.as_deref())?;

        if own.keepalive_secs.is_some() {
            self.no_equivalent(trail, "keepalive");
        }
        if own.rdp_clipboard.is_some() {
            self.no_equivalent(trail, "clipboard");
        }
        if let Some(RdpResolution::Fixed { width, height }) = own.rdp_resolution
            && !NAMED_SIZES.contains(&(width, height))
        {
            self.partly(
                trail,
                format!(
                    "its resolution {width}x{height} has no equivalent in mRemoteNG; written as fit to window"
                ),
            );
        }
        let resolution = match here.resolution {
            Some(RdpResolution::Fixed { width, height })
                if NAMED_SIZES.contains(&(width, height)) =>
            {
                format!("Res{width}x{height}")
            }
            _ => FIT.to_owned(),
        };
        let colors = match here.color_depth {
            Some(16) => "Colors16Bit",
            Some(24) => "Colors24Bit",
            _ => DEFAULT_COLORS,
        };

        if own.credential.is_some() {
            self.setters += 1;
        }
        let password = match own.credential {
            Some(id) if self.with_passwords => self.password(trail, id)?,
            _ => None,
        };
        if !self.with_passwords && protocol.is_some() && here.credential.is_some() {
            self.partly(trail, CREDENTIAL_LEFT_OUT);
        }

        let inherit = Inherit {
            username: own.username.is_none() && username == parent.username,
            password: own.credential.is_none(),
            domain: own.domain.is_none() && domain == parent.domain,
            port: false,
            resolution: own.rdp_resolution.is_none() && resolution == parent.resolution,
            colors: own.rdp_color_depth.is_none() && colors == parent.colors,
        };
        let password_in_effect = match own.credential {
            Some(_) => password.is_some(),
            None => parent.password_in_effect,
        };
        // fernjo reads an empty value as unset, inherited or not, and then takes the value of
        // whichever folder above has one
        for (what, differs) in [
            ("username", username.is_empty() && parent.username_above),
            (
                "domain",
                // fernjo ignores the domain for SSH
                domain.is_empty() && parent.domain_above && protocol != Some(Protocol::Ssh),
            ),
            ("password", !password_in_effect && parent.password_above),
        ] {
            if differs {
                self.problem(
                    trail,
                    format!(
                        "has no {what} here but its folder has one; fernjo would take the folder's value when importing it"
                    ),
                );
            }
        }

        let mut below = Below::default();
        // grown as the children are planned, as the top nodes are
        let mut written = Vec::new();
        let seen_by_children = Parent {
            username: &username,
            domain: &domain,
            resolution: &resolution,
            colors,
            username_above: parent.username_above || !username.is_empty(),
            domain_above: parent.domain_above || !domain.is_empty(),
            password_above: parent.password_above || password.is_some(),
            password_in_effect,
        };
        for child in children {
            let (planned, under) =
                self.node(child, &child.settings, &here, &seen_by_children, trail)?;
            below.all.add(under.all);
            below.portless.add(under.portless);
            written.push(planned);
        }

        let (protocol, port) = match protocol {
            Some(protocol) => {
                below.all = Protocols::of(protocol);
                below.portless = below.all;
                (
                    protocol,
                    here.port.unwrap_or_else(|| default_port(protocol)),
                )
            }
            None => {
                let decisive = match here.port {
                    Some(_) => below.all,
                    None => below.portless,
                };
                let protocol = if decisive.ssh_only() {
                    Protocol::Ssh
                } else {
                    Protocol::Rdp
                };
                (
                    protocol,
                    here.port.unwrap_or_else(|| default_port(protocol)),
                )
            }
        };
        if own.port.is_some() {
            below.portless = Protocols::default();
        }
        for (child, source) in written.iter_mut().zip(children) {
            inherit_port(child, &source.settings, Some(port));
        }

        let planned = ExportNode {
            id: node.id,
            is_folder: matches!(node.kind, NodeKind::Folder { .. }),
            protocol,
            name,
            description,
            hostname,
            port,
            username,
            domain,
            resolution,
            colors,
            password,
            inherit,
            children: written,
        };
        Ok((planned, below))
    }

    fn no_equivalent(&mut self, trail: &[String], setting: &str) {
        self.partly(
            trail,
            format!("its {setting} setting has no equivalent in mRemoteNG and is not carried over"),
        );
    }

    /// The password of a node that sets the credential `id` itself, or the report line saying why
    /// it has none. Past `MAX_EXPORT_PASSWORDS` passwords are only counted: the plan is refused.
    fn password(
        &mut self,
        trail: &[String],
        id: CredentialId,
    ) -> Result<Option<SecretString>, ExportError> {
        let why = match self.entries.get(&id).map(|e| e.secret) {
            None => MISSING_WITHOUT_PASSWORD,
            Some(CredentialSecret::PrivateKey) => KEY_WITHOUT_PASSWORD,
            Some(CredentialSecret::Password(password)) if password.expose_secret().is_empty() => {
                EMPTY_WITHOUT_PASSWORD
            }
            Some(CredentialSecret::Password(password)) => {
                self.passwords += 1;
                let bytes = password.expose_secret().len();
                // the reader measures the base64 of salt, nonce, ciphertext and tag
                if 4 * (48 + bytes).div_ceil(3) > MAX_PASSWORD_CHARS {
                    self.too_long(trail, "password");
                }
                if self.passwords > MAX_EXPORT_PASSWORDS {
                    return Ok(Some(SecretString::default()));
                }
                self.take(bytes)?;
                return Ok(Some(password.clone()));
            }
        };
        self.partly(trail, why);
        Ok(None)
    }
}
