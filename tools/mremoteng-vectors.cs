#:package BouncyCastle.Cryptography@2.6.2
#:property PublishAot=false

// Independent encrypt-side port of the mRemoteNG 2.6 secret format, used to generate known-answer
// vectors for the Rust decryptor in crates/fernjo-import (so it is not only tested against itself).
//   dotnet run tools/mremoteng-vectors.cs -- crates/fernjo-import/tests/fixtures
// Writes <dir>/vectors.json plus whole confCons.xml fixtures (default-key.xml, custom-key.xml, full-file.xml)
// with a ConfVersion 2.6 attribute set and, next to each, <name>.expected.json (the tree the Rust reader must
// produce; the passwords are synthetic and in clear). CI never runs this; the generated files are committed.
//
// Format: base64( salt[16] || nonce[16] || ciphertext || tag[16] ), AES-256-GCM with a 16-byte nonce and
// the salt as associated data; key = PBKDF2-HMAC-SHA1, 32-byte output, over the password with one byte per
// character (BouncyCastle's Pkcs5PasswordToBytes, which refuses a character above U+00FF, as mRemoteNG does).
// The encrypted text is UTF-8.
//
// Check mode, the other direction: a file fernjo exported is parsed and decrypted without any fernjo code.
//   cargo run -p fernjo-import --example mremoteng_export_sample -- <dir>
//   dotnet run tools/mremoteng-vectors.cs -- check <dir>/sample.xml <dir>/sample.expected.json
// The expected file is { "password", "iterations", "nodes": [ { "path", "password" | null } ] }, nodes in
// document order. Prints "OK: N nodes, M passwords" (exit 0) or one "FAIL:" line per mismatch (exit 1);
// exit 2 for a wrong command line. No password is ever printed.

using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Xml;
using System.Xml.Linq;
using Org.BouncyCastle.Crypto;
using Org.BouncyCastle.Crypto.Engines;
using Org.BouncyCastle.Crypto.Generators;
using Org.BouncyCastle.Crypto.Modes;
using Org.BouncyCastle.Crypto.Parameters;

if (args.Length > 0 && args[0] == "check")
{
    if (args.Length != 3)
    {
        Console.Error.WriteLine("usage: check <export.xml> <expected.json>");
        return 2;
    }
    return Check(args[1], args[2]);
}

var outDir = args.Length > 0 ? args[0] : "crates/fernjo-import/tests/fixtures";
Directory.CreateDirectory(outDir);

var cases = new (string Password, int Iterations, string Plaintext)[]
{
    ("mR3m", 1000, "Passw0rd!"),
    ("custom key 1", 5000, "s3cret-for-host"),
    ("pässwörd-§°ÿ", 1000, "Grüße, 世界 – 🔐"),
    ("mR3m", 1000, string.Concat(Enumerable.Range(0, 2000).Select(i => (char)('a' + i % 26)))),
};

var vectors = cases.Select(c => new Dictionary<string, object>
{
    ["password"] = c.Password,
    ["iterations"] = c.Iterations,
    ["plaintext"] = c.Plaintext,
    ["secret"] = Encrypt(c.Plaintext, c.Password, c.Iterations),
}).ToList();

var path = Path.Combine(outDir, "vectors.json");
File.WriteAllText(path, JsonSerializer.Serialize(vectors, new JsonSerializerOptions { WriteIndented = true }) + "\n");
Console.WriteLine($"wrote {vectors.Count} vectors to {path}");

// ---- whole-file fixtures ----------------------------------------------------------------------------------
var tree = new List<N>
{
    new("Container", "Servers", "All the servers", "", "", 3389, "admin", "CORP", "folder-pw-1", false, false, false, false, "", new List<N>
    {
        new("Connection", "web1", "Front <web> & \"proxy\"", "web1.example.com", "SSH2", 22, "root", "", "p@ss<&>\"'\\", false, false, false, false, "Default Settings", new()),
        new("Connection", "rdp1", "", "10.0.0.5", "RDP", 3389, "", "", "", true, true, true, true, "", new()),
        new("Container", "Nested", "", "", "", 3389, "", "", "", true, true, true, true, "", new List<N>
        {
            new("Connection", "db", "database", "db.example.com", "SSH2", 2222, "dbadmin", "EXAMPLE", "", false, true, false, false, "MySession", new()),
            new("Connection", "vnc1", "", "10.0.0.9", "VNC", 5900, "", "", "vnc-pw", false, false, false, false, "", new()),
        }),
    }),
    new("Connection", "jump", "", "jump.example.com", "SSH2", 22, "jumper", "", "Grüße, 世界 – 🔐", false, false, false, false, "", new()),
};

var files = new (string Name, string Key, int Iterations, bool FullFile)[]
{
    ("default-key", "mR3m", 1000, false),
    ("custom-key", "fixture-key-ünï", 5000, false),
    ("full-file", "fixture-key", 1000, true),
};
foreach (var f in files)
{
    File.WriteAllText(Path.Combine(outDir, f.Name + ".xml"), BuildFile(tree, f.Key, f.Iterations, f.FullFile), new UTF8Encoding(false));
    File.WriteAllText(Path.Combine(outDir, f.Name + ".expected.json"),
        JsonSerializer.Serialize(tree.Select(Expected).ToList(), new JsonSerializerOptions { WriteIndented = true }) + "\n");
    Console.WriteLine($"wrote fixture {f.Name}");
}
return 0;

static string BuildFile(List<N> tree, string key, int iterations, bool fullFile)
{
    var root = new XElement("Connections",
        new XAttribute("Name", "Connections"),
        new XAttribute("Export", "false"),
        new XAttribute("EncryptionEngine", "AES"),
        new XAttribute("BlockCipherMode", "GCM"),
        new XAttribute("KdfIterations", iterations),
        new XAttribute("FullFileEncryption", fullFile ? "true" : "false"),
        new XAttribute("Protected", Encrypt("ThisIsNotProtected", key, iterations)),
        new XAttribute("ConfVersion", "2.6"));
    var nodes = tree.Select(n => ToXml(n, key, iterations)).ToList();
    if (fullFile)
    {
        var inner = string.Concat(nodes.Select(n => n.ToString(SaveOptions.DisableFormatting)));
        root.Add(new XText(Encrypt(inner, key, iterations)));
    }
    else root.Add(nodes);
    return "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n" + root.ToString();
}

static XElement ToXml(N n, string key, int iterations)
{
    string B(bool b) => b ? "true" : "false";
    var e = new XElement("Node",
        new XAttribute("Name", n.Name), new XAttribute("Type", n.Kind), new XAttribute("Descr", n.Descr),
        new XAttribute("Icon", "mRemoteNG"), new XAttribute("Panel", "General"),
        new XAttribute("Id", Guid.NewGuid().ToString()),
        new XAttribute("Username", n.User), new XAttribute("Domain", n.Domain),
        new XAttribute("Password", n.Password.Length == 0 ? "" : Encrypt(n.Password, key, iterations)),
        new XAttribute("Hostname", n.Host), new XAttribute("Protocol", n.Protocol),
        new XAttribute("PuttySession", n.Putty), new XAttribute("Port", n.Port),
        new XAttribute("ConnectToConsole", "false"), new XAttribute("UseCredSsp", "true"),
        new XAttribute("RenderingEngine", "IE"), new XAttribute("ICAEncryptionStrength", "EncrBasic"),
        new XAttribute("RDPAuthenticationLevel", "NoAuth"), new XAttribute("RDPMinutesToIdleTimeout", "0"),
        new XAttribute("RDPAlertIdleTimeout", "false"), new XAttribute("LoadBalanceInfo", ""),
        new XAttribute("Colors", "Colors16Bit"), new XAttribute("Resolution", "FitToWindow"),
        new XAttribute("AutomaticResize", "true"), new XAttribute("DisplayWallpaper", "false"),
        new XAttribute("DisplayThemes", "false"), new XAttribute("EnableFontSmoothing", "false"),
        new XAttribute("EnableDesktopComposition", "false"), new XAttribute("CacheBitmaps", "false"),
        new XAttribute("RedirectDiskDrives", "false"), new XAttribute("RedirectPorts", "false"),
        new XAttribute("RedirectPrinters", "false"), new XAttribute("RedirectSmartCards", "false"),
        new XAttribute("RedirectSound", "DoNotPlay"), new XAttribute("SoundQuality", "Dynamic"),
        new XAttribute("RedirectKeys", "false"), new XAttribute("Connected", "false"),
        new XAttribute("PreExtApp", ""), new XAttribute("PostExtApp", ""), new XAttribute("MacAddress", ""),
        new XAttribute("UserField", ""), new XAttribute("ExtApp", ""),
        new XAttribute("VNCCompression", "CompNone"), new XAttribute("VNCEncoding", "EncHextile"),
        new XAttribute("VNCAuthMode", "AuthVNC"), new XAttribute("VNCProxyType", "ProxyNone"),
        new XAttribute("VNCProxyIP", ""), new XAttribute("VNCProxyPort", "0"),
        new XAttribute("VNCProxyUsername", ""), new XAttribute("VNCProxyPassword", ""),
        new XAttribute("VNCColors", "ColNormal"), new XAttribute("VNCSmartSizeMode", "SmartSNo"),
        new XAttribute("VNCViewOnly", "false"), new XAttribute("RDGatewayUsageMethod", "Never"),
        new XAttribute("RDGatewayHostname", ""), new XAttribute("RDGatewayUseConnectionCredentials", "Yes"),
        new XAttribute("RDGatewayUsername", ""), new XAttribute("RDGatewayPassword", ""),
        new XAttribute("RDGatewayDomain", ""),
        new XAttribute("InheritCacheBitmaps", "false"), new XAttribute("InheritColors", "false"),
        new XAttribute("InheritDescription", "false"), new XAttribute("InheritDisplayThemes", "false"),
        new XAttribute("InheritDisplayWallpaper", "false"), new XAttribute("InheritDomain", B(n.IDomain)),
        new XAttribute("InheritIcon", "false"), new XAttribute("InheritPanel", "false"),
        new XAttribute("InheritPassword", B(n.IPass)), new XAttribute("InheritPort", B(n.IPort)),
        new XAttribute("InheritProtocol", "false"), new XAttribute("InheritPuttySession", "false"),
        new XAttribute("InheritRedirectDiskDrives", "false"), new XAttribute("InheritResolution", "false"),
        new XAttribute("InheritUseConsoleSession", "false"), new XAttribute("InheritUseCredSsp", "false"),
        new XAttribute("InheritUsername", B(n.IUser)));
    if (n.Kind == "Container") { e.SetAttributeValue("Expanded", "true"); e.SetAttributeValue("Favorite", "false"); }
    e.Add(n.Children.Select(c => ToXml(c, key, iterations)));
    return e;
}

static Dictionary<string, object?> Expected(N n) => new()
{
    ["kind"] = n.Kind == "Container" ? "container" : "connection",
    ["name"] = n.Name,
    ["description"] = n.Descr,
    ["hostname"] = n.Host,
    ["protocol"] = n.Protocol,
    ["port"] = n.Port,
    ["username"] = n.User,
    ["domain"] = n.Domain,
    ["password"] = n.Password.Length == 0 ? null : n.Password,
    ["passwordError"] = false,
    ["inherit"] = new Dictionary<string, bool>
        { ["username"] = n.IUser, ["password"] = n.IPass, ["domain"] = n.IDomain, ["port"] = n.IPort },
    ["puttySession"] = n.Putty,
    ["children"] = n.Children.Select(Expected).ToList(),
};

static string Encrypt(string plaintext, string password, int iterations)
{
    var salt = RandomNumberGenerator.GetBytes(16);
    var nonce = RandomNumberGenerator.GetBytes(16);

    var key = DeriveKey(password, salt, iterations);

    var cipher = new GcmBlockCipher(new AesEngine());
    cipher.Init(true,new AeadParameters(new KeyParameter(key), 128, nonce, salt));
    var input = Encoding.UTF8.GetBytes(plaintext);
    var output = new byte[cipher.GetOutputSize(input.Length)];
    var len = cipher.ProcessBytes(input, 0, input.Length, output, 0);
    cipher.DoFinal(output, len);

    return Convert.ToBase64String(salt.Concat(nonce).Concat(output).ToArray());
}

// ---- check mode -------------------------------------------------------------------------------------------
static int Check(string xmlPath, string expectedPath)
{
    var failures = new List<string>();
    var nodeCount = 0;
    var passwordCount = 0;
    try
    {
        using var json = JsonDocument.Parse(File.ReadAllBytes(expectedPath));
        var key = json.RootElement.GetProperty("password").GetString()!;
        var iterations = json.RootElement.GetProperty("iterations").GetInt32();
        var expected = json.RootElement.GetProperty("nodes").EnumerateArray()
            .Select(n => (Path: n.GetProperty("path").GetString()!, Password: n.GetProperty("password").GetString()))
            .ToList();

        // strict: no DTD, only characters XML allows
        var settings = new XmlReaderSettings { DtdProcessing = DtdProcessing.Prohibit, CheckCharacters = true };
        XDocument document;
        using (var reader = XmlReader.Create(xmlPath, settings))
            document = XDocument.Load(reader);

        var root = document.Root!;
        if (root.Name != XName.Get("Connections", "http://mremoteng.org"))
            failures.Add("root: not mrng:Connections in the namespace http://mremoteng.org");
        if (!string.Equals(document.Declaration?.Encoding, "utf-8", StringComparison.OrdinalIgnoreCase))
            failures.Add("root: the XML declaration does not say UTF-8");
        foreach (var (name, value) in new (string, string?)[]
        {
            ("Name", "Connections"), ("Export", "false"), ("EncryptionEngine", "AES"), ("BlockCipherMode", "GCM"),
            ("KdfIterations", iterations.ToString()), ("FullFileEncryption", "false"), ("Protected", null),
            ("ConfVersion", "2.6"),
        })
        {
            var actual = (string?)root.Attribute(name);
            if (actual is null) failures.Add($"root: missing attribute {name}");
            else if (value is not null && actual != value) failures.Add($"root: attribute {name} is not \"{value}\"");
        }

        // mRemoteNG saves one word under its default key and another under a password of the user's own
        var expectedMarker = key == "mR3m" ? "ThisIsNotProtected" : "ThisIsProtected";
        if ((string?)root.Attribute("Protected") is { } marker
            && Decrypt(marker, key, iterations) != expectedMarker)
            failures.Add($"root: Protected does not decrypt to {expectedMarker} with the master password");

        var index = 0;
        Walk(root, "", "root");
        if (index < expected.Count)
            foreach (var missing in expected.Skip(index))
                failures.Add($"{missing.Path}: expected node is not in the file");

        // above is built from the file's names and is only compared; parentLabel is what messages show
        void Walk(XElement parent, string above, string parentLabel)
        {
            if (parent.Nodes().Any(n => n is XText t && !string.IsNullOrWhiteSpace(t.Value)))
                failures.Add($"{parentLabel}: has text content");
            foreach (var element in parent.Elements())
            {
                var position = index++;
                nodeCount++;
                // the expected path names the node in messages: a wrong file could hold anything in Name
                var label = position < expected.Count ? expected[position].Path : $"node {position + 1} (not expected)";
                var name = (string?)element.Attribute("Name");
                var path = above.Length == 0 ? name ?? "" : $"{above} / {name}";

                if (element.Name != "Node") failures.Add($"{label}: element is not Node");
                foreach (var required in new[]
                {
                    "Name", "Type", "Descr", "Id", "Username", "Domain", "Password", "Hostname", "Protocol", "Port",
                    "Resolution", "Colors",
                })
                    if (element.Attribute(required) is null) failures.Add($"{label}: missing attribute {required}");

                var type = (string?)element.Attribute("Type");
                if (type is not (null or "Container" or "Connection"))
                    failures.Add($"{label}: Type is neither Container nor Connection");
                if (type == "Container" && element.Attribute("Expanded") is null)
                    failures.Add($"{label}: missing attribute Expanded");
                if (type != "Container" && element.HasElements)
                    failures.Add($"{label}: a node that is not a Container has children");

                if (position >= expected.Count) failures.Add($"{label}: the file has more nodes than expected");
                else
                {
                    var want = expected[position];
                    if (path != want.Path) failures.Add($"{label}: the node at this position has another path");
                    if ((string?)element.Attribute("Password") is { } stored)
                    {
                        if (want.Password is null)
                        {
                            if (stored.Length != 0) failures.Add($"{label}: has a password, none expected");
                        }
                        else if (stored.Length == 0) failures.Add($"{label}: has no password, one expected");
                        else
                        {
                            var plain = Decrypt(stored, key, iterations);
                            if (plain is null) failures.Add($"{label}: Password does not decrypt");
                            else if (plain != want.Password) failures.Add($"{label}: Password differs");
                            else passwordCount++;
                        }
                    }
                }
                Walk(element, path, label);
            }
        }
    }
    // only the kind and place of an error: a parser message can quote the input
    catch (XmlException e)
    {
        failures.Add($"the export is not well-formed XML (line {e.LineNumber}, position {e.LinePosition})");
    }
    catch (Exception e)
    {
        failures.Add($"the check could not run ({e.GetType().Name})");
    }

    foreach (var failure in failures) Console.WriteLine($"FAIL: {failure}");
    if (failures.Count > 0) return 1;
    Console.WriteLine($"OK: {nodeCount} nodes, {passwordCount} passwords");
    return 0;
}

// null when the value is not base64, too short, not authentic under this key or not UTF-8
static string? Decrypt(string secret, string password, int iterations)
{
    try
    {
        var data = Convert.FromBase64String(secret);
        if (data.Length < 48) return null;
        var salt = data[..16];
        var nonce = data[16..32];
        var cipher = new GcmBlockCipher(new AesEngine());
        cipher.Init(false, new AeadParameters(new KeyParameter(DeriveKey(password, salt, iterations)), 128, nonce, salt));
        var output = new byte[cipher.GetOutputSize(data.Length - 32)];
        var len = cipher.ProcessBytes(data, 32, data.Length - 32, output, 0);
        len += cipher.DoFinal(output, len);
        return new UTF8Encoding(false, true).GetString(output, 0, len);
    }
    catch (Exception e) when (e is FormatException or InvalidCipherTextException or DecoderFallbackException)
    {
        return null;
    }
}

static byte[] DeriveKey(string password, byte[] salt, int iterations)
{
    var gen = new Pkcs5S2ParametersGenerator();
    gen.Init(PbeParametersGenerator.Pkcs5PasswordToBytes(password.ToCharArray()), salt, iterations);
    return ((KeyParameter)gen.GenerateDerivedMacParameters(256)).GetKey();
}

record N(string Kind,string Name, string Descr, string Host, string Protocol, int Port, string User, string Domain,
    string Password, bool IUser, bool IPass, bool IDomain, bool IPort, string Putty, List<N> Children);
