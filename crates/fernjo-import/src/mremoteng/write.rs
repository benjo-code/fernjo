//! Writing an export plan as a mRemoteNG `confCons.xml` (ConfVersion 2.6): the second step of the
//! export, after `export::plan`. Synchronous and in memory; nothing is written to disk here.
//!
//! The attribute set and its order are those of a file mRemoteNG itself wrote (the fixture
//! `owner-confCons.xml`). Passwords are encrypted one by one; names and hosts stay readable.

use fernjo_core::Protocol;
use secrecy::{ExposeSecret, SecretString};

use super::crypto::{self, DEFAULT_KEY, NOT_PROTECTED_MARKER, PROTECTED_MARKER};
use super::export::{
    DEFAULT_KEY_ITERATIONS, EXPORT_ITERATIONS, ExportError, ExportNode, ExportPlan, check_master,
};
use super::file::{Inherit, MAX_FILE_BYTES};

const INDENT: &str = "    ";

/// Where the value of a `Node` attribute comes from.
#[derive(Clone, Copy)]
enum Value {
    /// The same on every node: what fernjo has no setting for.
    Fixed(&'static str),
    /// The same on every folder; a connection does not have the attribute.
    FolderOnly(&'static str),
    Name,
    Type,
    Description,
    Id,
    Username,
    Domain,
    Password,
    Hostname,
    Protocol,
    Port,
    Colors,
    Resolution,
    /// One of the six inherit flags the plan decides.
    Inherit(fn(&Inherit) -> bool),
}

const OFF: Value = Value::Fixed("false");
const EMPTY: Value = Value::Fixed("");

/// Every attribute of a `Node` element, in the order mRemoteNG writes them.
const NODE_ATTRIBUTES: &[(&str, Value)] = &[
    ("Name", Value::Name),
    ("Type", Value::Type),
    ("Expanded", Value::FolderOnly("false")),
    ("Descr", Value::Description),
    ("Icon", Value::Fixed("mRemoteNG")),
    ("Panel", Value::Fixed("General")),
    ("Id", Value::Id),
    ("Username", Value::Username),
    ("Domain", Value::Domain),
    ("Password", Value::Password),
    ("Hostname", Value::Hostname),
    ("Protocol", Value::Protocol),
    ("PuttySession", Value::Fixed("Default Settings")),
    ("Port", Value::Port),
    ("ConnectToConsole", OFF),
    ("UseCredSsp", Value::Fixed("true")),
    ("RenderingEngine", Value::Fixed("IE")),
    ("ICAEncryptionStrength", Value::Fixed("EncrBasic")),
    ("RDPAuthenticationLevel", Value::Fixed("NoAuth")),
    ("RDPMinutesToIdleTimeout", Value::Fixed("0")),
    ("RDPAlertIdleTimeout", OFF),
    ("LoadBalanceInfo", EMPTY),
    ("Colors", Value::Colors),
    ("Resolution", Value::Resolution),
    ("AutomaticResize", Value::Fixed("true")),
    ("DisplayWallpaper", OFF),
    ("DisplayThemes", OFF),
    ("EnableFontSmoothing", OFF),
    ("EnableDesktopComposition", OFF),
    ("CacheBitmaps", OFF),
    ("RedirectDiskDrives", OFF),
    ("RedirectPorts", OFF),
    ("RedirectPrinters", OFF),
    ("RedirectSmartCards", OFF),
    ("RedirectSound", Value::Fixed("DoNotPlay")),
    ("SoundQuality", Value::Fixed("Dynamic")),
    ("RedirectKeys", OFF),
    ("Connected", OFF),
    ("PreExtApp", EMPTY),
    ("PostExtApp", EMPTY),
    ("MacAddress", EMPTY),
    ("UserField", EMPTY),
    ("ExtApp", EMPTY),
    ("VNCCompression", Value::Fixed("CompNone")),
    ("VNCEncoding", Value::Fixed("EncHextile")),
    ("VNCAuthMode", Value::Fixed("AuthVNC")),
    ("VNCProxyType", Value::Fixed("ProxyNone")),
    ("VNCProxyIP", EMPTY),
    ("VNCProxyPort", Value::Fixed("0")),
    ("VNCProxyUsername", EMPTY),
    ("VNCProxyPassword", EMPTY),
    ("VNCColors", Value::Fixed("ColNormal")),
    ("VNCSmartSizeMode", Value::Fixed("SmartSAspect")),
    ("VNCViewOnly", OFF),
    ("RDGatewayUsageMethod", Value::Fixed("Never")),
    ("RDGatewayHostname", EMPTY),
    ("RDGatewayUseConnectionCredentials", Value::Fixed("Yes")),
    ("RDGatewayUsername", EMPTY),
    ("RDGatewayPassword", EMPTY),
    ("RDGatewayDomain", EMPTY),
    ("InheritCacheBitmaps", OFF),
    ("InheritColors", Value::Inherit(|i| i.colors)),
    ("InheritDescription", OFF),
    ("InheritDisplayThemes", OFF),
    ("InheritDisplayWallpaper", OFF),
    ("InheritEnableFontSmoothing", OFF),
    ("InheritEnableDesktopComposition", OFF),
    ("InheritDomain", Value::Inherit(|i| i.domain)),
    ("InheritIcon", OFF),
    ("InheritPanel", OFF),
    ("InheritPassword", Value::Inherit(|i| i.password)),
    ("InheritPort", Value::Inherit(|i| i.port)),
    ("InheritProtocol", OFF),
    ("InheritPuttySession", OFF),
    ("InheritRedirectDiskDrives", OFF),
    ("InheritRedirectKeys", OFF),
    ("InheritRedirectPorts", OFF),
    ("InheritRedirectPrinters", OFF),
    ("InheritRedirectSmartCards", OFF),
    ("InheritRedirectSound", OFF),
    ("InheritSoundQuality", OFF),
    ("InheritResolution", Value::Inherit(|i| i.resolution)),
    ("InheritAutomaticResize", OFF),
    ("InheritUseConsoleSession", OFF),
    ("InheritUseCredSsp", OFF),
    ("InheritRenderingEngine", OFF),
    ("InheritUsername", Value::Inherit(|i| i.username)),
    ("InheritICAEncryptionStrength", OFF),
    ("InheritRDPAuthenticationLevel", OFF),
    ("InheritRDPMinutesToIdleTimeout", OFF),
    ("InheritRDPAlertIdleTimeout", OFF),
    ("InheritLoadBalanceInfo", OFF),
    ("InheritPreExtApp", OFF),
    ("InheritPostExtApp", OFF),
    ("InheritMacAddress", OFF),
    ("InheritUserField", OFF),
    ("InheritExtApp", OFF),
    ("InheritVNCCompression", OFF),
    ("InheritVNCEncoding", OFF),
    ("InheritVNCAuthMode", OFF),
    ("InheritVNCProxyType", OFF),
    ("InheritVNCProxyIP", OFF),
    ("InheritVNCProxyPort", OFF),
    ("InheritVNCProxyUsername", OFF),
    ("InheritVNCProxyPassword", OFF),
    ("InheritVNCColors", OFF),
    ("InheritVNCSmartSizeMode", OFF),
    ("InheritVNCViewOnly", OFF),
    ("InheritRDGatewayUsageMethod", OFF),
    ("InheritRDGatewayHostname", OFF),
    ("InheritRDGatewayUseConnectionCredentials", OFF),
    ("InheritRDGatewayUsername", OFF),
    ("InheritRDGatewayPassword", OFF),
    ("InheritRDGatewayDomain", OFF),
];

/// The least a node takes in the file, apart from its name, description, host, user name, domain
/// and password. `plan` counts it for every node, so a tree that cannot fit is refused before all
/// of it is planned. Derived from `NODE_ATTRIBUTES`; it must never be more than `write_node`
/// writes for any node, or `plan` would refuse a file that fits.
pub const MIN_NODE_BYTES: usize = min_node_bytes();

/// A top-level connection with the shortest value of every attribute.
const fn min_node_bytes() -> usize {
    let mut total = INDENT.len() + "<Node".len() + " />\n".len();
    let mut i = 0;
    while i < NODE_ATTRIBUTES.len() {
        let (name, source) = NODE_ATTRIBUTES[i];
        i += 1;
        let value = match source {
            // a connection does not have it
            Value::FolderOnly(_) => continue,
            Value::Fixed(value) => value.len(),
            // counted by the plan with their text, or empty
            Value::Name
            | Value::Description
            | Value::Username
            | Value::Domain
            | Value::Password
            | Value::Hostname => 0,
            // `Container` is a byte shorter, but a folder has `Expanded`
            Value::Type => "Connection".len(),
            // 32 hex digits and 4 hyphens
            Value::Id => 36,
            Value::Protocol => "RDP".len(),
            Value::Port => 1,
            Value::Colors => "Colors16Bit".len(),
            Value::Resolution => "Res800x600".len(),
            Value::Inherit(_) => "true".len(),
        };
        // ` name="value"`
        total += name.len() + value + 4;
    }
    total
}

/// The file of `plan`, encrypted under `master`, or under mRemoteNG's default key when the plan
/// holds no password and there is no master password.
///
/// The depth and password-count limits are not checked here: `write` relies on `plan` for them.
///
/// # Errors
/// `MasterPasswordMissing` (a plan with passwords and no master password),
/// `MasterPasswordTooShort`, `MasterPasswordCharacter`, `TooLarge` (more than the reader takes)
/// or `Encryption`.
pub fn write(plan: &ExportPlan, master: Option<&SecretString>) -> Result<Vec<u8>, ExportError> {
    match master {
        Some(master) => check_master(master)?,
        None if plan.passwords > 0 => return Err(ExportError::MasterPasswordMissing),
        None => {}
    }
    let default_key = SecretString::from(DEFAULT_KEY.to_owned());
    let (key, iterations, marker) = match master {
        Some(master) => (master, EXPORT_ITERATIONS, PROTECTED_MARKER),
        None => (&default_key, DEFAULT_KEY_ITERATIONS, NOT_PROTECTED_MARKER),
    };
    let protected =
        crypto::encrypt(marker, key, iterations).map_err(|_| ExportError::Encryption)?;

    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<mrng:Connections xmlns:mrng=\"http://mremoteng.org\"",
    );
    let iterations = iterations.to_string();
    for (name, value) in [
        ("Name", "Connections"),
        ("Export", "false"),
        ("EncryptionEngine", "AES"),
        ("BlockCipherMode", "GCM"),
        ("KdfIterations", iterations.as_str()),
        ("FullFileEncryption", "false"),
        ("Protected", protected.as_str()),
        ("ConfVersion", "2.6"),
    ] {
        attribute(&mut out, name, value);
    }
    out.push_str(">\n");
    for node in &plan.nodes {
        write_node(&mut out, node, 1, master)?;
    }
    out.push_str("</mrng:Connections>\n");
    check_size(&out)?;
    Ok(out.into_bytes())
}

/// One node and everything below it; `level` is 1 for a top node. The recursion is bounded by the
/// plan's depth limit.
fn write_node(
    out: &mut String,
    node: &ExportNode,
    level: usize,
    master: Option<&SecretString>,
) -> Result<(), ExportError> {
    // never under the default key, whatever the plan's count says
    let password = match &node.password {
        Some(password) => {
            let master = master.ok_or(ExportError::MasterPasswordMissing)?;
            crypto::encrypt(password.expose_secret(), master, EXPORT_ITERATIONS)
                .map_err(|_| ExportError::Encryption)?
        }
        None => String::new(),
    };
    let id = node.id.to_string();
    let port = node.port.to_string();

    indent(out, level);
    out.push_str("<Node");
    for &(name, source) in NODE_ATTRIBUTES {
        let value: &str = match source {
            Value::Fixed(value) => value,
            Value::FolderOnly(value) if node.is_folder => value,
            Value::FolderOnly(_) => continue,
            Value::Name => &node.name,
            Value::Type if node.is_folder => "Container",
            Value::Type => "Connection",
            Value::Description => &node.description,
            Value::Id => &id,
            Value::Username => &node.username,
            Value::Domain => &node.domain,
            Value::Password => &password,
            Value::Hostname => &node.hostname,
            Value::Protocol => match node.protocol {
                Protocol::Ssh => "SSH2",
                Protocol::Rdp => "RDP",
            },
            Value::Port => &port,
            Value::Colors => node.colors,
            Value::Resolution => &node.resolution,
            Value::Inherit(flag) => {
                if flag(&node.inherit) {
                    "true"
                } else {
                    "false"
                }
            }
        };
        attribute(out, name, value);
    }
    let childless = node.children.is_empty();
    out.push_str(if childless { " />\n" } else { ">\n" });
    // per node, so the buffer never grows far past the limit
    check_size(out)?;
    if childless {
        return Ok(());
    }
    for child in &node.children {
        write_node(out, child, level + 1, master)?;
    }
    indent(out, level);
    out.push_str("</Node>\n");
    Ok(())
}

fn check_size(out: &str) -> Result<(), ExportError> {
    if out.len() > MAX_FILE_BYTES {
        return Err(ExportError::TooLarge);
    }
    Ok(())
}

fn indent(out: &mut String, level: usize) {
    for _ in 0..level {
        out.push_str(INDENT);
    }
}

/// ` name="value"`. The one way a value gets into the file.
fn attribute(out: &mut String, name: &str, value: &str) {
    out.push(' ');
    out.push_str(name);
    out.push_str("=\"");
    escape(out, value);
    out.push('"');
}

/// Appends `value` as the content of an attribute. Tab and line breaks become references, so a
/// parser does not turn them into spaces; characters XML 1.0 does not allow are dropped.
fn escape(out: &mut String, value: &str) {
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\t' => out.push_str("&#x9;"),
            '\n' => out.push_str("&#xA;"),
            '\r' => out.push_str("&#xD;"),
            '\0'..='\u{1F}' | '\u{FFFE}' | '\u{FFFF}' => {}
            c => out.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escaping_covers_markup_and_white_space_and_drops_what_xml_forbids() {
        let mut out = String::new();
        escape(
            &mut out,
            "a&<>\"'\t\n\r\0\u{1}\u{B}\u{C}\u{1F}\u{FFFE}\u{FFFF} \u{7F}\u{FFFD}\u{10000}z",
        );
        assert_eq!(
            out,
            "a&amp;&lt;&gt;&quot;&apos;&#x9;&#xA;&#xD; \u{7F}\u{FFFD}\u{10000}z"
        );
    }
}
