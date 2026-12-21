use crate::error::ApiError;
use serde::{Deserialize, Serialize};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub router: Router,
    #[serde(default)]
    pub app: App,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Router {
    pub ip: String,
    pub username: String,
    #[serde(default)]
    pub password: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BandPreset {
    /// Derived from the bands themselves (`B1+B3+B20`), never typed by hand.
    pub name: String,
    /// Band numbers, ascending, de-duplicated.
    pub bands: Vec<u8>,
}

impl BandPreset {
    pub fn new(bands: &[u8]) -> BandPreset {
        let mut bands: Vec<u8> = bands.to_vec();
        bands.sort_unstable();
        bands.dedup();
        BandPreset {
            name: if bands.is_empty() {
                "-".into()
            } else {
                bands
                    .iter()
                    .map(|b| format!("B{b}"))
                    .collect::<Vec<_>>()
                    .join("+")
            },
            bands,
        }
    }
}

/// Ready-made merges, kept inside the band list this firmware actually lists.
/// They are the starting point, not a closed set: the user can save their own.
pub fn default_presets() -> Vec<BandPreset> {
    [
        vec![1, 3],
        vec![3, 20],
        vec![1, 3, 8],
        vec![1, 3, 20, 28],
        vec![1, 3, 5, 8, 20, 28],
    ]
    .iter()
    .map(|b| BandPreset::new(b))
    .collect()
}

/// A throughput test spends the user's data, so every bound is explicit and
/// clamped: a typo costs a retry, never a gigabyte.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Speedtest {
    /// Seconds the download loop runs. The byte cap can stop it earlier.
    pub duration_secs: u64,
    /// Hard cap on download bytes.
    pub max_mb: u64,
    /// Upload payload size, streamed in one request.
    pub upload_mb: u64,
    /// Skip the upload: the answer arrives sooner and costs a tenth of the data.
    pub download_only: bool,
    /// Plain HTTP only: this binary carries no TLS stack.
    pub download_url: String,
    pub upload_url: String,
    /// Host the run pings twice, once quiet and once while bytes move. ICMP.
    #[serde(default = "default_ping_host")]
    pub ping_host: String,
}

fn default_ping_host() -> String {
    "1.1.1.1".into()
}

impl Default for Speedtest {
    fn default() -> Self {
        Speedtest {
            duration_secs: 8,
            max_mb: 60,
            upload_mb: 10,
            download_only: false,
            // `{bytes}` is replaced per run with `max_mb * 1_000_000`, so the
            // server is never asked for more than the byte cap will read.
            download_url: "http://speed.cloudflare.com/__down?bytes={bytes}".into(),
            upload_url: "http://speed.cloudflare.com/__up".into(),
            ping_host: default_ping_host(),
        }
    }
}

impl Speedtest {
    pub fn sanitised(&self) -> Speedtest {
        Speedtest {
            duration_secs: self.duration_secs.clamp(1, 30),
            max_mb: self.max_mb.clamp(5, 500),
            upload_mb: self.upload_mb.clamp(1, 100),
            download_only: self.download_only,
            download_url: self.download_url.clone(),
            upload_url: self.upload_url.clone(),
            ping_host: self.ping_host.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NetworkGlyphs {
    #[default]
    Portable,
    Enhanced,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct App {
    pub refresh_ms: u64,
    pub timeout_ms: u64,
    pub theme: String,
    pub view: String,
    pub graph_style: String,
    pub budget_gb: u64,
    /// `true` includes serial/IMEI/WAN/client identities in `e` reports.
    #[serde(default)]
    pub report_identity: bool,
    /// `None` = the key was never written, so the built-in merges are used.
    /// `Some([])` = the user deleted every preset and means it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presets: Option<Vec<BandPreset>>,
    #[serde(default)]
    pub kitty_latency: bool,
    #[serde(default)]
    pub kitty_bars: bool,
    #[serde(default)]
    pub speedtest: Speedtest,
    /// Seconds to keep re-reading after a write before calling it a failure.
    #[serde(default = "default_verify_secs")]
    pub verify_secs: u64,
}

fn default_verify_secs() -> u64 {
    20
}

impl Default for App {
    fn default() -> Self {
        App {
            refresh_ms: 600,
            timeout_ms: 3000,
            theme: "terminal".into(),
            view: "full".into(),
            graph_style: "braille".into(),
            budget_gb: 100,
            report_identity: false,
            presets: None,
            kitty_latency: false,
            kitty_bars: false,
            speedtest: Speedtest::default(),
            verify_secs: default_verify_secs(),
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Config {
            router: Router {
                ip: "192.168.8.1".into(),
                username: "admin".into(),
                password: String::new(),
            },
            app: App::default(),
        }
    }
}

pub fn config_path(explicit: Option<PathBuf>) -> Result<PathBuf, ApiError> {
    if let Some(p) = explicit {
        return Ok(p);
    }
    let base =
        dirs::config_dir().ok_or_else(|| ApiError::Config("no XDG_CONFIG_HOME or HOME".into()))?;
    Ok(base.join("routwatch").join("config.toml"))
}

/// `[app] network_glyphs`, the line glyphs of the Network plots. It lives
/// beside `App` rather than in it, so `App` keeps a stable shape for code
/// that builds or matches it field by field.
#[derive(Deserialize, Default)]
struct GlyphsFile {
    #[serde(default)]
    app: GlyphsApp,
}

#[derive(Deserialize, Default)]
struct GlyphsApp {
    /// `enhanced` adds the Legacy Computing half diagonals, which a font
    /// may lack.
    #[serde(default)]
    network_glyphs: Option<NetworkGlyphs>,
}

fn glyphs_in(text: &str) -> Result<Option<NetworkGlyphs>, toml::de::Error> {
    toml::from_str::<GlyphsFile>(text).map(|f| f.app.network_glyphs)
}

/// The Network glyphs a config file asks for; `portable` when the file or
/// the key is absent. A value other than `portable` or `enhanced` is an
/// error, as a wrong value of any other key is.
pub fn load_network_glyphs(explicit: Option<PathBuf>) -> Result<NetworkGlyphs, ApiError> {
    let path = config_path(explicit)?;
    let Ok(text) = fs::read_to_string(&path) else {
        return Ok(NetworkGlyphs::default());
    };
    glyphs_in(&text)
        .map(Option::unwrap_or_default)
        .map_err(|e| ApiError::Config(format!("{}: {e}", path.display())))
}

/// Puts `network_glyphs = "<v>"` into the `[app]` table of a serialized
/// config.
fn with_glyphs(body: &str, glyphs: NetworkGlyphs) -> String {
    let line = format!(
        "network_glyphs = \"{}\"\n",
        match glyphs {
            NetworkGlyphs::Portable => "portable",
            NetworkGlyphs::Enhanced => "enhanced",
        }
    );
    match body.find("[app]\n") {
        Some(i) => {
            let at = i + "[app]\n".len();
            format!("{}{line}{}", &body[..at], &body[at..])
        }
        None => format!("{body}\n[app]\n{line}"),
    }
}

pub fn generate(explicit: Option<PathBuf>) -> Result<PathBuf, ApiError> {
    let path = config_path(explicit)?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| ApiError::Config(format!("{dir:?}: {e}")))?;
    }
    if path.exists() {
        return Err(ApiError::Config(format!(
            "{} already exists; refusing to overwrite",
            path.display()
        )));
    }
    let body = toml::to_string_pretty(&Config::default())
        .map_err(|e| ApiError::Config(format!("serialize: {e}")))?;
    let body = with_glyphs(&body, NetworkGlyphs::default());
    let header = "# routwatch config - see `routwatch --help`\n\
                  # Password is optional here: prefer ROUTWATCH_PASSWORD or secret-tool.\n";
    // Created 0600 from the first byte, never 0644 and then chmod: the file can
    // hold a password, and the window between the two calls is readable.
    crate::output::write_private(&path, format!("{header}{body}").as_bytes(), true)
        .map_err(|e| ApiError::Config(format!("{}: {e}", path.display())))?;
    Ok(path)
}

/// Persist settings changed in the UI. Always leaves the file at 0600.
pub fn save(explicit: Option<PathBuf>, cfg: &Config) -> Result<PathBuf, ApiError> {
    let path = config_path(explicit)?;
    let body =
        toml::to_string_pretty(cfg).map_err(|e| ApiError::Config(format!("serialize: {e}")))?;
    // `Config` does not carry the glyph key, so a rewrite keeps the one the
    // file already has.
    let kept = fs::read_to_string(&path)
        .ok()
        .and_then(|t| glyphs_in(&t).ok().flatten());
    let body = match kept {
        Some(g) => with_glyphs(&body, g),
        None => body,
    };
    let header = "# routwatch config - see `routwatch --help`\n\
                  # Password is optional here: prefer ROUTWATCH_PASSWORD or secret-tool.\n";
    crate::output::write_private(&path, format!("{header}{body}").as_bytes(), true)
        .map_err(|e| ApiError::Config(format!("{}: {e}", path.display())))?;
    Ok(path)
}

pub fn load(explicit: Option<PathBuf>) -> Result<Config, ApiError> {
    let path = config_path(explicit)?;
    let meta =
        fs::metadata(&path).map_err(|e| ApiError::Config(format!("{}: {e}", path.display())))?;
    // A directory reads as mode 0755 and the chmod advice below would be
    // nonsense: --config takes the path of a file.
    if meta.is_dir() {
        return Err(ApiError::Config(format!(
            "{} is a directory; --config takes the path of a file",
            path.display()
        )));
    }
    let mode = meta.permissions().mode() & 0o777;
    if mode & 0o077 != 0 {
        return Err(ApiError::Config(format!(
            "{} is mode {:o}; run `chmod 600 {}` (it may hold a password)",
            path.display(),
            mode,
            path.display()
        )));
    }
    let raw = fs::read_to_string(&path)
        .map_err(|e| ApiError::Config(format!("{}: {e}", path.display())))?;
    let mut cfg: Config =
        toml::from_str(&raw).map_err(|e| ApiError::Config(format!("{}: {e}", path.display())))?;
    // ROUTWATCH_IP overrides the router address: lets a script or a broken-link
    // test point somewhere else without editing the config file.
    if let Ok(ip) = std::env::var("ROUTWATCH_IP") {
        if !ip.trim().is_empty() {
            cfg.router.ip = ip.trim().to_string();
        }
    }
    Ok(cfg)
}

/// Load the config, or the built-in defaults when the file simply does not
/// exist.
///
/// Only the commands that never log in use this (`preview`, `replay` and the
/// other offline commands `run` lists): a layout review on a fresh machine - or
/// on a CI runner - must not require `--generate-config` first. A file that
/// exists but is unreadable,
/// world-readable or malformed is still an error, so the 0600 guarantee is not
/// weakened.
pub fn load_or_default(explicit: Option<PathBuf>) -> Result<Config, ApiError> {
    let path = config_path(explicit)?;
    match fs::metadata(&path) {
        Ok(_) => load(Some(path)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
        Err(e) => Err(ApiError::Config(format!("{}: {e}", path.display()))),
    }
}

/// Password ladder, in the documented order. Empty means "not provided here".
///
/// `stdin_password` is the value `--password-stdin` already read, so the ladder
/// can name that rung; passing `None` means the flag was not used. The returned
/// label is what `doctor` prints, which is why the ladder is the only place the
/// sources are named.
pub const CREDENTIAL_SOURCES: &str =
    "--password-stdin, env:ROUTWATCH_PASSWORD, secret-tool, config.toml";

/// The rung that answered. A diagnostic that claims a source the lookup never
/// consults is a lie, so both come from this enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialSource {
    Stdin,
    Env,
    Keyring,
    Config,
}

impl CredentialSource {
    pub const ALL: [CredentialSource; 4] = [
        CredentialSource::Stdin,
        CredentialSource::Env,
        CredentialSource::Keyring,
        CredentialSource::Config,
    ];

    pub fn label(self) -> &'static str {
        match self {
            CredentialSource::Stdin => "--password-stdin",
            CredentialSource::Env => "env:ROUTWATCH_PASSWORD",
            CredentialSource::Keyring => "secret-tool",
            CredentialSource::Config => "config.toml",
        }
    }
}

pub fn resolve_password(
    cfg_password: &str,
    stdin_password: Option<&str>,
) -> Result<(String, CredentialSource), ApiError> {
    if let Some(value) = stdin_password {
        if !value.is_empty() {
            return Ok((value.to_string(), CredentialSource::Stdin));
        }
    }
    if let Ok(v) = std::env::var("ROUTWATCH_PASSWORD") {
        if !v.is_empty() {
            return Ok((v, CredentialSource::Env));
        }
    }
    if let Some(v) = secret_lookup() {
        return Ok((v, CredentialSource::Keyring));
    }
    if !cfg_password.is_empty() {
        return Ok((cfg_password.to_string(), CredentialSource::Config));
    }
    Err(ApiError::Config(format!(
        "no credentials (checked {CREDENTIAL_SOURCES})"
    )))
}

/// libsecret lookup; a missing binary is not an error, just a skipped rung.
pub fn secret_lookup() -> Option<String> {
    let out = std::process::Command::new("secret-tool")
        .args(["lookup", "service", "routwatch"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

#[cfg(test)]
mod credential_tests {
    use super::*;

    /// `doctor` prints `source: <label>` and told users it had checked
    /// `--password-stdin` while the ladder never asked for it. The rung is now a
    /// real rung, and this is the test that fails if it stops being one.
    #[test]
    fn the_stdin_password_is_a_rung_the_ladder_climbs() {
        let (password, source) =
            resolve_password("", Some("from-stdin")).expect("a piped password is a credential");
        assert_eq!(password, "from-stdin");
        assert_eq!(source, CredentialSource::Stdin);
    }

    /// The failure text is built from `CREDENTIAL_SOURCES`, and every word in it
    /// has to be a source this enum can actually report - otherwise the message
    /// is advertising a rung that does not exist, which is the original bug.
    #[test]
    fn the_credential_message_names_only_rungs_the_lookup_uses() {
        for source in CredentialSource::ALL {
            assert!(
                CREDENTIAL_SOURCES.contains(source.label()),
                "{:?} is missing from the message: {CREDENTIAL_SOURCES}",
                source
            );
        }
        let listed = CREDENTIAL_SOURCES.split(", ").count();
        assert_eq!(
            listed,
            CredentialSource::ALL.len(),
            "a rung is listed twice"
        );
    }

    /// A configured password still answers when nothing is piped, and stdin wins
    /// over the file when both exist (the flag is explicit).
    #[test]
    fn an_explicit_stdin_password_beats_the_config_file() {
        let (password, source) =
            resolve_password("from-config", Some("from-stdin")).expect("stdin wins");
        assert_eq!(password, "from-stdin");
        assert_eq!(source, CredentialSource::Stdin);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// 600 ms is the cadence a 30 s soak carried with 132 reads and no busy
    /// code; the read tail, not the timer, is what the screen waits for.
    #[test]
    fn the_default_cadence_is_the_measured_one() {
        let cfg = Config::default();
        assert_eq!(cfg.app.refresh_ms, 600);
    }

    const MINIMAL: &str = r#"
[router]
ip = "192.168.8.1"
username = "admin"

[app]
refresh_ms = 2000
timeout_ms = 3000
theme = "terminal"
view = "full"
graph_style = "braille"
budget_gb = 100
"#;

    #[test]
    fn presets_default_when_the_key_is_absent_but_empty_is_respected() {
        let cfg: Config = toml::from_str(MINIMAL).unwrap();
        assert!(
            cfg.app.presets.is_none(),
            "an old config must fall back to the built-in merges"
        );

        // An explicitly empty list means the user deleted them all; it must not
        // silently grow the defaults back on load.
        let with_empty = format!("{MINIMAL}\npresets = []\n");
        let cfg: Config = toml::from_str(&with_empty).unwrap();
        assert_eq!(cfg.app.presets, Some(Vec::new()));
    }

    #[test]
    fn presets_round_trip_through_the_file() {
        let dir = std::env::temp_dir().join(format!("routwatch-presets-{}", std::process::id()));
        let path = dir.join("config.toml");
        std::fs::create_dir_all(&dir).unwrap();

        let mut cfg = Config::default();
        cfg.app.presets = Some(vec![BandPreset::new(&[20, 3, 1])]);
        save(Some(path.clone()), &cfg).unwrap();

        let loaded = load(Some(path.clone())).unwrap();
        let presets = loaded.app.presets.expect("presets survive a save/load");
        assert_eq!(presets.len(), 1);
        assert_eq!(presets[0].name, "B1+B3+B20", "name is derived and sorted");
        assert_eq!(presets[0].bands, vec![1, 3, 20]);

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_missing_file_falls_back_to_defaults_but_a_bad_one_does_not() {
        let dir = std::env::temp_dir().join(format!("routwatch-default-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let absent = dir.join("config.toml");

        // No file at all: defaults, so preview/replay work on a fresh machine.
        let cfg = load_or_default(Some(absent.clone())).expect("defaults without a file");
        assert_eq!(cfg.router.ip, "192.168.8.1");
        assert_eq!(cfg.app.theme, "terminal");
        assert!(cfg.app.presets.is_none());

        // A file that exists but is world-readable is still refused.
        std::fs::write(&absent, "[router]\nip = \"10.0.0.1\"\nusername = \"u\"\n").unwrap();
        std::fs::set_permissions(&absent, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(
            load_or_default(Some(absent.clone())).is_err(),
            "0600 must still be enforced when the file exists"
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_config_carrying_a_removed_mode_still_loads_and_normalises_to_braille() {
        let dir = std::env::temp_dir().join(format!("routwatch-retired-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(
            &path,
            MINIMAL.replace("graph_style = \"braille\"", "graph_style = \"bars\""),
        )
        .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();

        let cfg = load(Some(path.clone())).expect("a retired graph style must not fail the load");
        assert_eq!(
            cfg.app.graph_style, "bars",
            "the file is read, not rejected"
        );
        let choice = crate::theme::GraphStyle::resolve(&cfg.app.graph_style)
            .expect("a retired value still resolves");
        assert_eq!(choice.style, crate::theme::GraphStyle::Braille);
        assert!(choice.notice.is_some(), "and it says what replaced it");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn network_glyphs_default_to_portable_and_reject_other_values() {
        let dir = std::env::temp_dir().join(format!("routwatch-glyphs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        let read = |extra: &str| {
            std::fs::write(&path, format!("{MINIMAL}{extra}")).unwrap();
            load_network_glyphs(Some(path.clone()))
        };
        assert_eq!(read("").unwrap(), NetworkGlyphs::Portable);
        assert_eq!(
            read("network_glyphs = \"enhanced\"\n").unwrap(),
            NetworkGlyphs::Enhanced
        );
        assert!(read("network_glyphs = 2\n").is_err());
        assert!(read("network_glyphs = \"slanted\"\n").is_err());
        // The key does not break the rest of the file.
        assert!(
            toml::from_str::<Config>(&format!("{MINIMAL}network_glyphs = \"enhanced\"\n")).is_ok()
        );
        assert_eq!(
            load_network_glyphs(Some(dir.join("absent.toml"))).unwrap(),
            NetworkGlyphs::Portable
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn saved_config_keeps_network_glyphs() {
        let dir =
            std::env::temp_dir().join(format!("routwatch-glyphs-save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        crate::output::write_private(
            &path,
            format!("{MINIMAL}network_glyphs = \"enhanced\"\n").as_bytes(),
            true,
        )
        .unwrap();
        let mut cfg = load(Some(path.clone())).unwrap();
        cfg.app.theme = "dracula".into();
        save(Some(path.clone()), &cfg).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("network_glyphs = \"enhanced\""), "{text}");
        assert_eq!(load(Some(path.clone())).unwrap().app.theme, "dracula");
        assert_eq!(
            load_network_glyphs(Some(path.clone())).unwrap(),
            NetworkGlyphs::Enhanced
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn save_then_load_round_trips_and_stays_0600() {
        let dir = std::env::temp_dir().join(format!("routwatch-cfg-{}", std::process::id()));
        let path = dir.join("config.toml");
        std::fs::create_dir_all(&dir).unwrap();

        let mut cfg = Config::default();
        cfg.app.theme = "dracula".into();
        cfg.app.view = "dense".into();
        cfg.app.graph_style = "braille".into();
        cfg.app.refresh_ms = 1500;
        cfg.app.budget_gb = 250;

        let written = save(Some(path.clone()), &cfg).unwrap();
        assert_eq!(written, path);
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "settings file must stay private");

        let loaded = load(Some(path.clone())).unwrap();
        assert_eq!(loaded.app.theme, "dracula");
        assert_eq!(loaded.app.view, "dense");
        assert_eq!(loaded.app.graph_style, "braille");
        assert_eq!(loaded.app.refresh_ms, 1500);
        assert_eq!(loaded.app.budget_gb, 250);
        assert_eq!(
            load_network_glyphs(Some(path.clone())).unwrap(),
            NetworkGlyphs::Portable
        );

        // a world-readable file is refused, not silently accepted
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(load(Some(path.clone())).is_err());

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn generate_is_private_and_has_no_dead_keys() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("rw-gen-{}", std::process::id()));
        let path = dir.join("config.toml");
        std::fs::remove_dir_all(&dir).ok();

        generate(Some(path.clone())).expect("generate");
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "config must be private from creation");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("secure_trust"), "dead key came back: {text}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_old_config_without_a_speedtest_block_still_loads() {
        let cfg: Config = toml::from_str(MINIMAL).expect("old config");
        assert_eq!(cfg.app.speedtest.max_mb, 60);
        assert_eq!(cfg.app.speedtest.upload_mb, 10);
        assert!(!cfg.app.speedtest.download_only);
        assert!(cfg.app.speedtest.download_url.starts_with("http://"));
        assert_eq!(cfg.app.speedtest.ping_host, "1.1.1.1");
    }

    #[test]
    fn a_speedtest_block_without_ping_host_keeps_the_default() {
        // The block is complete except for `ping_host`, so the default is what the
        // field's serde attribute supplies, not the absence of the table.
        let raw = format!(
            "{MINIMAL}\n[app.speedtest]\nduration_secs = 4\nmax_mb = 10\nupload_mb = 2\n\
             download_only = true\ndownload_url = \"http://x/d\"\nupload_url = \"http://x/u\"\n"
        );
        let cfg: Config = toml::from_str(&raw).expect("speedtest block");
        assert_eq!(cfg.app.speedtest.ping_host, "1.1.1.1");
        assert_eq!(cfg.app.speedtest.duration_secs, 4);
    }

    #[test]
    fn a_hand_edited_speedtest_block_is_clamped() {
        let s = Speedtest {
            duration_secs: 0,
            max_mb: 100_000,
            upload_mb: 0,
            ..Speedtest::default()
        };
        let s = s.sanitised();
        assert_eq!(s.duration_secs, 1);
        assert_eq!(s.max_mb, 500);
        assert_eq!(s.upload_mb, 1);
    }

    #[test]
    fn the_upload_payload_is_bounded_before_it_is_allocated() {
        // The meter writes zeros into a fixed buffer; nothing allocates the body
        // whole, so this clamp bounds what can leave the machine per press.
        let s = Speedtest {
            upload_mb: 100_000,
            ..Speedtest::default()
        }
        .sanitised();
        assert_eq!(s.upload_mb, 100);
    }

    #[test]
    fn a_config_without_verify_secs_gets_twenty() {
        let cfg: Config =
            toml::from_str("[router]\nip = \"192.168.8.1\"\nusername = \"admin\"\n").unwrap();
        assert_eq!(cfg.app.verify_secs, 20);
    }
}
