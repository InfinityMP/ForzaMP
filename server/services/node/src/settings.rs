//! `server.toml` (SERVER.md §5): written at the first start with every default commented out;
//! read at every start (a flag wins over it, it wins over the default). Only the subset of TOML
//! the file uses is read: comments, `key = value` lines (a basic string, an integer, `true` or
//! `false`) and the `[games]` table of game folders. Anything else is exit 2 naming the line.

use fi_lobby::routes::identity::IdentitySettings;
use std::collections::BTreeMap;
use std::path::Path;

/// A value of the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    /// A basic string.
    Text(String),
    /// An integer.
    Int(i64),
    /// `true` or `false`.
    Bool(bool),
}

/// The file's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerToml {
    /// The top-level settings that are set.
    pub values: BTreeMap<String, Value>,
    /// `[games]`: game id → its `Mount` folder.
    pub games: BTreeMap<String, String>,
    /// Retired keys found in the file ([`RETIRED`]): ignored, named once at start, dropped the
    /// next time the file is written.
    pub retired: Vec<String>,
}

/// The top-level keys this build knows, with their default as the commented line shows it.
pub const KEYS: [(&str, &str); 18] = [
    ("name", "\"ForzaMP\""),
    ("port", "8140"),
    ("bind", "\"0.0.0.0\""),
    ("capacity", "16"),
    ("public_address", "\"\""),
    ("upnp", "true"),
    ("client_address", "\"peer\""),
    ("trusted_proxies", "\"127.0.0.0/8,::1\""),
    ("games", "\"fh2,fm5,fh3\""),
    ("max_lobbies", "-1"),
    ("lan_discovery", "true"),
    ("lan_discovery_port", "8141"),
    ("relay_port", "8142"),
    ("beholder_url", "\"\""),
    ("public_endpoint", "\"\""),
    ("region", "\"\""),
    ("identity_url", "\"https://id.anarqz.dev\""),
    ("identity_internal_url", "\"\""),
];

/// Removed keys (SERVER.md §5): a file that still has one starts, the key is ignored with one line
/// and dropped the next time the server writes the file.
pub const RETIRED: [&str; 3] = ["beholder", "listing", "registrations_per_hour"];

/// `lan_discovery_port` (SERVER.md §5, §11): 1-65535, default
/// [`fi_protocol::server::LAN_DISCOVERY_PORT`].
pub fn lan_discovery_port(value: Option<i64>) -> Result<u16, String> {
    match value {
        None => Ok(fi_protocol::server::LAN_DISCOVERY_PORT),
        Some(n) => u16::try_from(n)
            .ok()
            .filter(|p| *p > 0)
            .ok_or_else(|| "server.toml lan_discovery_port: 1-65535".to_owned()),
    }
}

/// `relay_port`: the UDP port of the relay for private lobbies on players' PCs, default 8142; `0`
/// turns it off, and every private lobby runs on this server.
pub fn relay_port(value: Option<i64>) -> Result<Option<u16>, String> {
    match value {
        None => Ok(Some(8142)),
        Some(n) => u16::try_from(n)
            .map(|p| (p > 0).then_some(p))
            .map_err(|_| "server.toml relay_port: 0 (off) or 1-65535".to_owned()),
    }
}

/// `max_lobbies` (SERVER.md §5; OD-254 M2): `-1` (the default) is no lobby count limit, only the
/// player `capacity` and the engine's memory limit the lobbies; `1` to the engine's own maximum
/// ([`lobby_engine::cli::PUBLIC_MAX_WORLDS`]) is a ceiling. `None` in, `None` out.
pub fn max_lobbies(value: Option<i64>) -> Result<Option<u32>, String> {
    let max = lobby_engine::cli::PUBLIC_MAX_WORLDS;
    match value {
        None | Some(-1) => Ok(None),
        Some(n) => u32::try_from(n)
            .ok()
            .filter(|n| (1..=max).contains(&u64::from(*n)))
            .map(Some)
            .ok_or_else(|| format!("server.toml max_lobbies: -1 (no limit) or 1-{max}")),
    }
}

/// Whether `name` is a valid `name` (1-48 characters, no control character, no outer space).
pub fn name_ok(name: &str) -> bool {
    (1..=48).contains(&name.chars().count())
        && !name.chars().any(char::is_control)
        && name.trim() == name
}

/// Whether `text` is `host[:port]` (a host name or IP literal, an optional port 1-65535).
pub fn public_address_ok(text: &str) -> bool {
    if text.is_empty() || text.len() > 255 || text.contains('/') || text.contains(' ') {
        return false;
    }
    match text.rsplit_once(':') {
        Some((h, p)) if !h.ends_with(']') && h.contains(':') => {
            // a bare IPv6 literal without brackets has no port
            text.parse::<std::net::Ipv6Addr>().is_ok() && !p.is_empty()
        }
        Some((h, p)) => !h.is_empty() && p.parse::<u16>().is_ok_and(|p| p > 0),
        None => true,
    }
}

/// A `games` list: comma separated ids this build serves (`fh2`, `fm5`, `fh3`), each once.
pub fn game_list(text: &str) -> Option<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for g in text.split(',').map(str::trim) {
        if !crate::gamedata::SERVED.contains(&g) || out.iter().any(|o| o == g) {
            return None;
        }
        out.push(g.to_owned());
    }
    (!out.is_empty()).then_some(out)
}

/// `identity_url`, `identity_internal_url`, and the public addresses identity tokens may name:
/// `public_endpoint`, and `public_address` as a player enters it (its port, else `port`).
pub fn identity(
    toml: &ServerToml,
    public_address: Option<&str>,
    port: u16,
) -> Result<IdentitySettings, String> {
    let origin = |key: &str| match toml.text(key) {
        Some(v) if !fi_identity::origin_ok(v) => Err(format!(
            "server.toml {key}: http(s)://host[:port], no path and no trailing /"
        )),
        v => Ok(v.map(str::to_owned)),
    };
    let mut audiences: Vec<String> = origin("public_endpoint")?.into_iter().collect();
    audiences.extend(public_address.map(|a| {
        if a.parse::<std::net::Ipv6Addr>().is_ok() {
            format!("http://[{a}]:{port}")
        } else if a.ends_with(']') || !a.contains(':') {
            format!("http://{a}:{port}")
        } else {
            format!("http://{a}")
        }
    }));
    for a in &mut audiences {
        a.make_ascii_lowercase();
    }
    let default = IdentitySettings::default();
    Ok(IdentitySettings {
        issuer: origin("identity_url")?.unwrap_or(default.issuer),
        internal: origin("identity_internal_url")?,
        audiences,
    })
}

fn parse_value(text: &str) -> Option<Value> {
    let t = text.trim();
    if let Some(inner) = t.strip_prefix('"').and_then(|r| r.strip_suffix('"')) {
        let mut out = String::new();
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            match c {
                '\\' => match chars.next()? {
                    '\\' => out.push('\\'),
                    '"' => out.push('"'),
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    _ => return None,
                },
                '"' => return None,
                c => out.push(c),
            }
        }
        return Some(Value::Text(out));
    }
    match t {
        "true" => Some(Value::Bool(true)),
        "false" => Some(Value::Bool(false)),
        _ => t.parse::<i64>().ok().map(Value::Int),
    }
}

/// A basic TOML string.
pub fn quote(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

impl ServerToml {
    /// Parses the file's text; `Err` names the line (exit 2).
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut out = Self::default();
        let mut in_games = false;
        for (n, raw) in text.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if line.starts_with('[') {
                in_games = match line {
                    "[games]" => true,
                    _ => return Err(format!("server.toml line {}: unknown table", n + 1)),
                };
                continue;
            }
            let (k, v) = line
                .split_once('=')
                .ok_or_else(|| format!("server.toml line {}: not key = value", n + 1))?;
            let k = k.trim();
            let v =
                parse_value(v).ok_or_else(|| format!("server.toml line {}: a bad value", n + 1))?;
            if in_games {
                match v {
                    Value::Text(dir) if crate::gamedata::SERVED.contains(&k) => {
                        out.games.insert(k.to_owned(), dir);
                    }
                    _ => {
                        return Err(format!(
                            "server.toml line {}: [games] takes fh2 = \"<folder>\"",
                            n + 1
                        ));
                    }
                }
            } else if RETIRED.contains(&k) {
                if !out.retired.iter().any(|r| r == k) {
                    out.retired.push(k.to_owned());
                }
            } else {
                if !KEYS.iter().any(|(key, _)| *key == k) {
                    return Err(format!("server.toml line {}: unknown setting {k}", n + 1));
                }
                out.values.insert(k.to_owned(), v);
            }
        }
        Ok(out)
    }

    /// Reads `path`; `None` when it does not exist.
    pub fn read(path: &Path) -> Result<Option<Self>, String> {
        match std::fs::read_to_string(path) {
            Ok(t) => Self::parse(&t).map(Some),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err("server.toml cannot be read".into()),
        }
    }

    /// The file's text: every known key, the set ones uncommented, the others as commented
    /// defaults; then `[games]`.
    pub fn render(&self) -> String {
        let mut out = String::from(
            "# forzamp-server settings (SERVER.md §5). A flag wins over this file; a line left\n\
             # commented uses the default shown. Restart the server after editing.\n\n",
        );
        for (k, default) in KEYS {
            match self.values.get(k) {
                Some(Value::Text(t)) => out.push_str(&format!("{k} = {}\n", quote(t))),
                Some(Value::Int(i)) => out.push_str(&format!("{k} = {i}\n")),
                Some(Value::Bool(b)) => out.push_str(&format!("{k} = {b}\n")),
                None => out.push_str(&format!("# {k} = {default}\n")),
            }
        }
        out.push_str("\n# The game install's Mount folder per game (written when --game-dir passes).\n[games]\n");
        if self.games.is_empty() {
            out.push_str("# fh2 = \"/path/to/ForzaHorizon2/Mount\"\n");
        }
        for (g, d) in &self.games {
            out.push_str(&format!("{g} = {}\n", quote(d)));
        }
        out
    }

    /// A text setting.
    pub fn text(&self, key: &str) -> Option<&str> {
        match self.values.get(key) {
            Some(Value::Text(t)) if !t.is_empty() => Some(t),
            _ => None,
        }
    }

    /// An integer setting.
    pub fn int(&self, key: &str) -> Option<i64> {
        match self.values.get(key) {
            Some(Value::Int(i)) => Some(*i),
            _ => None,
        }
    }

    /// A boolean setting.
    pub fn bool(&self, key: &str) -> Option<bool> {
        match self.values.get(key) {
            Some(Value::Bool(b)) => Some(*b),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retired_directory_keys_are_ignored_and_dropped_at_the_next_write() {
        let t = ServerToml::parse(
            "name = \"Club\"\nbeholder = \"https://b.example\"\nlisting = true\nlisting = false\nregistrations_per_hour = 5\n",
        )
        .unwrap();
        assert_eq!(t.retired, ["beholder", "listing", "registrations_per_hour"]);
        assert_eq!(t.text("name"), Some("Club"));
        assert!(!t.values.contains_key("beholder"));
        let again = t.render();
        assert!(
            !again.contains("beholder =") && !again.contains("listing ="),
            "{again}"
        );
        assert!(ServerToml::parse(&again).unwrap().retired.is_empty());
        // Any other unknown key is still refused.
        assert!(ServerToml::parse("announce = true\n").is_err());
    }

    #[test]
    fn the_network_is_the_default_and_both_public_addresses_count() {
        let of = |t: &str, at: Option<&str>| identity(&ServerToml::parse(t).unwrap(), at, 8140);
        assert_eq!(of("", None), Ok(IdentitySettings::default()));
        let s = of(
            "identity_url = \"http://192.0.2.9:7999\"\npublic_endpoint = \"https://Play.example.net\"\n",
            Some("play.example.net"),
        )
        .unwrap();
        assert_eq!(
            (s.issuer.as_str(), s.internal),
            ("http://192.0.2.9:7999", None)
        );
        assert_eq!(
            s.audiences,
            ["https://play.example.net", "http://play.example.net:8140"]
        );
        for (address, named) in [
            ("192.0.2.10:9000", "http://192.0.2.10:9000"),
            ("2001:db8::1", "http://[2001:db8::1]:8140"),
            ("[2001:db8::1]", "http://[2001:db8::1]:8140"),
            ("[2001:db8::1]:9000", "http://[2001:db8::1]:9000"),
        ] {
            assert_eq!(of("", Some(address)).unwrap().audiences, [named]);
        }
        assert!(of("identity_url = \"https://id.example.net/\"\n", None).is_err());
        assert!(of("public_endpoint = \"play.example.net\"\n", None).is_err());
    }

    #[test]
    fn relay_port_is_a_port_or_off() {
        assert_eq!(relay_port(None), Ok(Some(8142)));
        assert_eq!(relay_port(Some(0)), Ok(None));
        assert_eq!(relay_port(Some(9000)), Ok(Some(9000)));
        assert!(relay_port(Some(-1)).is_err());
        assert!(relay_port(Some(70_000)).is_err());
    }

    #[test]
    fn lan_discovery_port_is_a_port() {
        assert_eq!(lan_discovery_port(None), Ok(8141));
        assert_eq!(lan_discovery_port(Some(48_141)), Ok(48_141));
        assert!(lan_discovery_port(Some(0)).is_err());
        assert!(lan_discovery_port(Some(70_000)).is_err());
        assert!(ServerToml::parse("lan_discovery_port = 9141\nupnp = false\n").is_ok());
    }
}
