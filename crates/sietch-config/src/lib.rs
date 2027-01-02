//! Pure configuration schema, parsing, and validation.
//!
//! Config comes from `sietch.toml` and `conf.d/*.toml`. The caller reads the
//! files and passes their text as [`Source`]s, in order; rules from later
//! files come after rules from earlier ones. Every problem is reported with
//! the file and line it comes from.

mod edit;
mod invite;
mod receive;

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use sietch_rules::{Engine, RuleSpec, RuleTest, TestSpec};
pub use sietch_sched::{Schedule, When};
pub use sietch_types::JobPriority;
use sietch_types::{DestinationId, DeviceId, PlanId, PluginId, Retention, SecretRef};

pub use edit::{
    EditError, PasswordEdit, add_destination, add_plan, add_receive, defines_destination,
    defines_plan, defines_plugin, defines_receive, defines_secret_provider, enroll_volume,
    insert_rule, move_rule, remove_destination, remove_plugin, remove_receive, remove_rule,
    remove_secret_provider, replace_rule, set_plugin_enabled, set_rule_enabled, set_secret_default,
    update_destination, upsert_plugin, upsert_secret_provider,
};
pub use invite::{INVITE_VERSION, Invite, join_config};
pub use receive::{Receive, ReceiveSpec};

/// Top-level sietch configuration, from one file or several merged.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub device: DeviceConfig,
    #[serde(default)]
    pub destination: BTreeMap<DestinationId, DestinationConfig>,
    #[serde(default)]
    pub plan: BTreeMap<PlanId, PlanConfig>,
    #[serde(default)]
    pub rule: Vec<RuleSpec>,
    #[serde(default)]
    pub test: Vec<TestSpec>,
    #[serde(default)]
    pub receive: Vec<ReceiveSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub safety: Option<SafetyConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notify: Option<NotifyConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secrets: Option<SecretsConfig>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub secret_provider: BTreeMap<String, SecretProviderConfig>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub plugin: BTreeMap<PluginId, PluginConfig>,
}

/// Configured state and explicit capability grants for a shipped or third-party
/// WASM plugin (`[plugin.<id>]`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginConfig {
    /// Whether this plugin is enabled to run.
    #[serde(default)]
    pub enabled: bool,
    /// Install source for third-party plugins (`git+https://...#<ref>` or
    /// `dev:<dir>`). Omitted for shipped plugins.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Explicitly approved capabilities granted to this plugin.
    #[serde(default)]
    pub grants: sietch_plugin::Capabilities,
    /// True when an update requested new capabilities that have not yet been
    /// explicitly approved by the user; blocks execution until approved.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pending_update: bool,
}

/// Which store is used by default for newly sealed secrets (`[secrets]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum SecretStoreChoice {
    Keychain,
    Provider(String),
}

impl SecretStoreChoice {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Keychain => "keychain",
            Self::Provider(name) => name.as_str(),
        }
    }
}

impl TryFrom<String> for SecretStoreChoice {
    type Error = String;

    fn try_from(value: String) -> Result<Self, String> {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Err("`secrets.default` cannot be empty".to_owned());
        }
        if trimmed == "keychain" {
            Ok(Self::Keychain)
        } else {
            Ok(Self::Provider(trimmed.to_owned()))
        }
    }
}

impl From<SecretStoreChoice> for String {
    fn from(choice: SecretStoreChoice) -> Self {
        choice.as_str().to_owned()
    }
}

/// Default secret store preferences (`[secrets]`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecretsConfig {
    /// Default secret store (`"keychain"` or a configured `[secret_provider.<name>]`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<SecretStoreChoice>,
}

/// Kind of a configured secret provider (`1password` or a plugin id).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum ProviderKind {
    OnePassword,
    Plugin(PluginId),
}

impl ProviderKind {
    pub fn as_str(&self) -> &str {
        match self {
            Self::OnePassword => "1password",
            Self::Plugin(id) => id.as_str(),
        }
    }
}

impl TryFrom<String> for ProviderKind {
    type Error = String;

    fn try_from(value: String) -> Result<Self, String> {
        if value == "1password" {
            Ok(Self::OnePassword)
        } else {
            PluginId::new(value)
                .map(Self::Plugin)
                .map_err(|err| format!("invalid secret provider kind: {err}"))
        }
    }
}

impl From<ProviderKind> for String {
    fn from(kind: ProviderKind) -> Self {
        kind.as_str().to_owned()
    }
}

/// A configured secret provider (`[secret_provider.<name>]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecretProviderConfig {
    /// Provider kind (`"1password"` or a secret-provider plugin id).
    pub kind: ProviderKind,
    /// Secret reference to the provider's bootstrap token (never plaintext).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<SecretRef>,
    /// Optional default vault for onboarding suggestions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vault: Option<String>,
    /// Whether sietch may save newly generated secrets into this provider
    /// (defaults to `false`, read-only).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub writable: bool,
    /// Optional secret URI scheme handled by this provider (defaults to `"op"`
    /// for `"1password"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheme: Option<String>,
}

impl SecretProviderConfig {
    /// The URI scheme this provider handles (e.g. `"op"` for `"1password"`).
    pub fn effective_scheme(&self) -> &str {
        if let Some(scheme) = &self.scheme {
            scheme.as_str()
        } else {
            match &self.kind {
                ProviderKind::OnePassword => "op",
                ProviderKind::Plugin(id) => id.as_str(),
            }
        }
    }
}

/// When a run is held: at least `share` percent of the plan's files
/// changed or went since its last run, and at least `files` of them
/// ([ADR 0017](../../.workflow/decisions/adr/0017-held-runs-and-alerts.md)).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SafetyConfig {
    #[serde(default = "SafetyConfig::default_share")]
    pub share: u8,
    #[serde(default = "SafetyConfig::default_files")]
    pub files: u64,
}

impl SafetyConfig {
    const fn default_share() -> u8 {
        50
    }

    const fn default_files() -> u64 {
        20
    }
}

impl Default for SafetyConfig {
    fn default() -> Self {
        Self {
            share: Self::default_share(),
            files: Self::default_files(),
        }
    }
}

/// How this computer tells its person about alerts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotifyConfig {
    /// New alerts, and alerts that come back, as desktop notifications.
    #[serde(default = "NotifyConfig::default_desktop")]
    pub desktop: bool,
}

impl NotifyConfig {
    const fn default_desktop() -> bool {
        true
    }
}

impl Default for NotifyConfig {
    fn default() -> Self {
        Self {
            desktop: Self::default_desktop(),
        }
    }
}

/// This device, as the other devices of the setup know it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceConfig {
    /// The device's name in the catalog and in its snapshots: the hostname
    /// if not set. Changing it makes the device a new one.
    pub id: Option<DeviceId>,
}

/// Where backups are stored: a storage plugin and that plugin's settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DestinationConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<Volume>,
    pub plugin: PluginId,
    /// Where the repository's password comes from. Without it, the device
    /// derives a password of its own from its key
    /// ([ADR 0011](../../.workflow/decisions/adr/0011-devices-and-read-keys.md)), and
    /// `sietch dest password` shows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<SecretRef>,
    /// How often this device checks its repository there: weekly if not
    /// set; `manual` checks only when asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<Schedule>,
    /// Everything else belongs to the plugin, which validates it.
    #[serde(flatten)]
    pub settings: toml::Table,
}

/// A destination's storage, checked as far as sietch can without the plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Storage {
    /// A folder on this computer: a disk, or a mounted network share.
    Local { path: String },
    /// A folder in Google Drive (ADR 0012).
    Gdrive(GdriveConfig),
    /// A Backblaze B2 bucket with add-only ransomware protection (B-0004).
    B2(B2Config),
    /// Any third-party WASM storage plugin configured under `[plugin.<id>]`.
    Plugin(PluginStorageConfig),
}

/// A `b2` destination's settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct B2Config {
    pub bucket: String,
    pub prefix: String,
    pub key_id: String,
    pub app_key: SecretRef,
    /// Optional API endpoint override (defaults to Backblaze B2 production).
    pub api_url: Option<String>,
}

/// A third-party WASM storage plugin's raw settings.
/// Secret fields are identified from the plugin manifest's `FieldSpec { secret: true }`
/// in the daemon rather than guessed from setting values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginStorageConfig {
    pub plugin: PluginId,
    pub settings: BTreeMap<String, String>,
}

/// The prefix a `b2` destination uses when its config names none.
pub const B2_PREFIX: &str = "sietch";

/// A `gdrive` destination's settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GdriveConfig {
    /// The folder sietch makes in My Drive.
    pub folder: String,
    /// The OAuth client sietch signs in as.
    pub client_id: String,
    pub client_secret: SecretRef,
    /// The refresh token `sietch dest sign-in` printed.
    pub token: Option<SecretRef>,
}

/// The folder a `gdrive` destination uses when its config names none.
pub const GDRIVE_FOLDER: &str = "sietch";

/// How often a destination is checked when its config doesn't say.
pub const CHECK_DEFAULT: Schedule = Schedule::Every(7 * 24 * 60 * 60);

impl DestinationConfig {
    /// How often this device checks its repository there.
    pub fn check_schedule(&self) -> Schedule {
        self.check.unwrap_or(CHECK_DEFAULT)
    }
}

impl Storage {
    /// The secrets reaching this storage takes.
    pub fn secrets(&self) -> Vec<&SecretRef> {
        match self {
            Self::Local { .. } => Vec::new(),
            Self::Gdrive(drive) => std::iter::once(&drive.client_secret)
                .chain(drive.token.as_ref())
                .collect(),
            Self::B2(b2) => vec![&b2.app_key],
            // Third-party plugin secret fields are declared in `plugin.toml`
            // (`FieldSpec { secret: true }`) and resolved by the daemon.
            Self::Plugin(_) => Vec::new(),
        }
    }
}

impl DestinationConfig {
    /// The storage this destination names, with `~` expanded.
    pub fn storage(&self, home: &str) -> Result<Storage, String> {
        match self.plugin.as_str() {
            "local" => self.local(home),
            "gdrive" => self.gdrive().map(Storage::Gdrive),
            "b2" => self.b2().map(Storage::B2),
            _ => self.generic_plugin().map(Storage::Plugin),
        }
    }

    fn string_settings(
        &self,
        plugin: &str,
        known: &[&str],
    ) -> Result<BTreeMap<&str, &str>, String> {
        let mut found = BTreeMap::new();
        for (key, value) in &self.settings {
            if !known.contains(&key.as_str()) {
                return Err(format!("the `{plugin}` plugin has no setting `{key}`"));
            }
            let toml::Value::String(text) = value else {
                return Err(format!("`{key}` must be a string"));
            };
            found.insert(key.as_str(), text.as_str());
        }
        Ok(found)
    }

    fn local(&self, home: &str) -> Result<Storage, String> {
        let settings = self.string_settings("local", &["path"])?;
        let path = settings
            .get("path")
            .ok_or("the `local` plugin needs a `path`")?;
        let expanded = sietch_rules::expand_home(path, home);
        match sietch_rules::normalize(&expanded) {
            Some(path) if path.starts_with('/') => Ok(Storage::Local { path }),
            _ => Err(format!(
                "`path` must be absolute or start with `~/`, not `{path}`"
            )),
        }
    }

    fn gdrive(&self) -> Result<GdriveConfig, String> {
        let settings =
            self.string_settings("gdrive", &["folder", "client_id", "client_secret", "token"])?;
        let folder = settings.get("folder").copied().unwrap_or(GDRIVE_FOLDER);
        if folder.is_empty() || folder.contains(['/', '\\', '\'']) || folder.starts_with('.') {
            return Err(format!(
                "`folder` must be one folder name, without `/`, `\\` or `'`, not `{folder}`"
            ));
        }
        let client_id = settings.get("client_id").ok_or(
            "the `gdrive` plugin needs a `client_id`: the OAuth client sietch signs in as",
        )?;
        let secret = |key: &str| -> Result<Option<SecretRef>, String> {
            settings
                .get(key)
                .map(|text| {
                    SecretRef::new(*text)
                        .map_err(|err| format!("`{key}` must be a secret reference: {err}"))
                })
                .transpose()
        };
        Ok(GdriveConfig {
            folder: folder.to_owned(),
            client_id: (*client_id).to_owned(),
            client_secret: secret("client_secret")?
                .ok_or("the `gdrive` plugin needs a `client_secret`, as a secret reference")?,
            token: secret("token")?,
        })
    }

    fn b2(&self) -> Result<B2Config, String> {
        let settings =
            self.string_settings("b2", &["bucket", "prefix", "key_id", "app_key", "api_url"])?;
        let bucket = settings
            .get("bucket")
            .copied()
            .filter(|s| !s.trim().is_empty())
            .ok_or("the `b2` plugin needs a `bucket`")?;
        let prefix = settings
            .get("prefix")
            .copied()
            .unwrap_or(B2_PREFIX)
            .trim_matches('/');
        if prefix.contains('\\') || prefix.starts_with('.') {
            return Err(format!(
                "`prefix` cannot contain `\\` or start with `.`, not `{prefix}`"
            ));
        }
        let key_id = settings
            .get("key_id")
            .copied()
            .filter(|s| !s.trim().is_empty())
            .ok_or("the `b2` plugin needs a `key_id`")?;
        let app_key_raw = settings
            .get("app_key")
            .copied()
            .ok_or("the `b2` plugin needs an `app_key`, as a secret reference")?;
        let app_key = SecretRef::new(app_key_raw)
            .map_err(|err| format!("`app_key` must be a secret reference: {err}"))?;
        let api_url = settings
            .get("api_url")
            .copied()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned);
        Ok(B2Config {
            bucket: bucket.to_owned(),
            prefix: prefix.to_owned(),
            key_id: key_id.to_owned(),
            app_key,
            api_url,
        })
    }

    fn generic_plugin(&self) -> Result<PluginStorageConfig, String> {
        let mut settings = BTreeMap::new();
        for (key, value) in &self.settings {
            let toml::Value::String(text) = value else {
                return Err(format!("`{key}` must be a string"));
            };
            settings.insert(key.clone(), text.clone());
        }
        Ok(PluginStorageConfig {
            plugin: self.plugin.clone(),
            settings,
        })
    }
}

/// A removable Linux filesystem and its exact, absolute mount point.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Volume {
    pub mount: String,
    pub uuid: String,
}

impl Volume {
    fn valid(&self) -> bool {
        self.mount != "/"
            && sietch_rules::normalize(&self.mount).as_ref() == Some(&self.mount)
            && !self.uuid.is_empty()
            && self
                .uuid
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-')
    }
}

/// Recurring backup plan configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_volume: Option<Volume>,
    pub destination: DestinationId,
    pub schedule: Schedule,
    /// Conditions the plan waits for.
    #[serde(default)]
    pub when: When,
    #[serde(default)]
    pub priority: JobPriority,
    /// Which snapshots cleanup keeps. Without it, cleanup removes nothing.
    #[serde(default)]
    pub retention: Option<Retention>,
    /// Pinged after each run: the URL on success, the URL with `/fail` on
    /// failure, as healthchecks.io takes them. A secret reference keeps the
    /// URL out of the config.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ping: Option<Ping>,
}

/// Where a plan's runs are reported: a URL, or a secret reference to one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum Ping {
    Url(String),
    Secret(SecretRef),
}

impl TryFrom<String> for Ping {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        if text.starts_with("https://") || text.starts_with("http://") {
            return Ok(Self::Url(text));
        }
        SecretRef::new(text)
            .map(Self::Secret)
            .map_err(|err| format!("`ping` must be an http(s) URL or a secret reference: {err}"))
    }
}

impl From<Ping> for String {
    fn from(ping: Ping) -> Self {
        match ping {
            Ping::Url(url) => url,
            Ping::Secret(secret) => secret.into(),
        }
    }
}

/// One config file's name (as shown in messages) and text.
#[derive(Debug, Clone, Copy)]
pub struct Source<'a> {
    pub name: &'a str,
    pub text: &'a str,
}

/// Where something was written: a file and a 1-based line.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
pub struct Origin {
    pub file: String,
    pub line: usize,
}

impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.file, self.line)
    }
}

/// Where a rule lives: its file, line, and index among that file's rules.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
pub struct RuleOrigin {
    #[serde(flatten)]
    pub at: Origin,
    #[serde(skip)]
    pub index_in_file: usize,
}

/// One problem with the config.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub origin: Option<Origin>,
    pub message: String,
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.origin {
            Some(origin) => write!(f, "{origin}: {}", self.message),
            None => f.write_str(&self.message),
        }
    }
}

/// Every problem found in the config.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub struct Diagnostics(pub Vec<Diagnostic>);

impl fmt::Display for Diagnostics {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (idx, diagnostic) in self.0.iter().enumerate() {
            if idx > 0 {
                f.write_str("\n")?;
            }
            write!(f, "{diagnostic}")?;
        }
        Ok(())
    }
}

/// Config that parsed and validated, with its rules compiled.
#[derive(Debug, Clone)]
pub struct Loaded {
    pub config: Config,
    /// Where each rule of `config.rule` is written, by index.
    pub rule_origins: Vec<RuleOrigin>,
    pub engine: Engine,
    /// The `[[test]]` entries, checked and ready to run.
    pub tests: Vec<RuleTest>,
    /// Where each test is written, by index.
    pub test_origins: Vec<Origin>,
    /// The `[[receive]]` entries, checked, in order.
    pub receives: Vec<Receive>,
    /// Where each receive is written, by index.
    pub receive_origins: Vec<Origin>,
}

impl Loaded {
    /// The receive called `name`.
    pub fn receive(&self, name: &str) -> Option<&Receive> {
        self.receives.iter().find(|r| r.name() == name)
    }
}

fn line_of(text: &str, offset: usize) -> usize {
    text[..offset.min(text.len())].matches('\n').count() + 1
}

/// Lines where each `[[name]]` entry of a file starts.
fn array_lines(text: &str, name: &str) -> Vec<usize> {
    let Ok(doc) = toml_edit::Document::parse(text) else {
        return Vec::new();
    };
    doc.get(name)
        .and_then(toml_edit::Item::as_array_of_tables)
        .map(|tables| {
            tables
                .iter()
                .map(|t| t.span().map_or(1, |span| line_of(text, span.start)))
                .collect()
        })
        .unwrap_or_default()
}

/// How messages name a test: `test #2` or ``test #2 `name` ``.
pub fn test_label(idx: usize, spec: &TestSpec) -> String {
    match &spec.name {
        Some(name) => format!("test #{} `{name}`", idx + 1),
        None => format!("test #{}", idx + 1),
    }
}

impl Loaded {
    /// Runs every `[[test]]`.
    pub fn run_tests(&self, ctx: &sietch_rules::EvalContext) -> Vec<sietch_rules::TestOutcome> {
        self.tests
            .iter()
            .map(|t| t.run(&self.engine, ctx))
            .collect()
    }

    /// The tests that fail here but didn't fail in `before`, as messages:
    /// what keeps an edit from being saved. A test is the same test when
    /// it's written the same, wherever it moved; a new test that fails
    /// counts too, and so does every failing test when there was no config
    /// that loaded before.
    pub fn newly_failing(
        &self,
        before: Option<&Self>,
        ctx: &sietch_rules::EvalContext,
    ) -> Vec<String> {
        let failed_before: Vec<&TestSpec> = before.map_or_else(Vec::new, |before| {
            before
                .run_tests(ctx)
                .iter()
                .zip(&before.config.test)
                .filter(|(outcome, _)| !outcome.passed)
                .map(|(_, spec)| spec)
                .collect()
        });
        self.run_tests(ctx)
            .into_iter()
            .enumerate()
            .filter(|(idx, outcome)| {
                !outcome.passed && !failed_before.contains(&&self.config.test[*idx])
            })
            .map(|(idx, outcome)| {
                let spec = &self.config.test[idx];
                format!(
                    "{}: {} {}: {}",
                    self.test_origins[idx],
                    test_label(idx, spec),
                    spec.path,
                    outcome.problems.join("; ")
                )
            })
            .collect()
    }
}

impl Config {
    /// Parses and validates config from `sources`, in order, and compiles its
    /// rules with `~` meaning `home`.
    pub fn load(sources: &[Source<'_>], home: &str) -> Result<Loaded, Diagnostics> {
        let mut problems = Vec::new();
        let mut config = Config::default();
        let mut rule_origins = Vec::new();
        let mut test_origins = Vec::new();
        let mut receive_origins = Vec::new();
        let mut defined_in: BTreeMap<String, &str> = BTreeMap::new();

        for source in sources {
            let part: Config = match toml::from_str(source.text) {
                Ok(part) => part,
                Err(err) => {
                    problems.push(Diagnostic {
                        origin: Some(Origin {
                            file: source.name.to_owned(),
                            line: err.span().map_or(1, |s| line_of(source.text, s.start)),
                        }),
                        message: err.message().trim().to_owned(),
                    });
                    continue;
                }
            };
            let file_only = |message: String| Diagnostic {
                origin: Some(Origin {
                    file: source.name.to_owned(),
                    line: 1,
                }),
                message,
            };
            if let Some(id) = part.device.id {
                if let Some(first) = defined_in.insert("device.id".to_owned(), source.name) {
                    problems.push(file_only(format!(
                        "the device id is already set in {first}"
                    )));
                }
                config.device.id = Some(id);
            }
            if let Some(safety) = part.safety {
                if let Some(first) = defined_in.insert("safety".to_owned(), source.name) {
                    problems.push(file_only(format!("`[safety]` is already set in {first}")));
                }
                if safety.share > 100 {
                    problems.push(file_only(
                        "`[safety] share` is a percent, from 0 (hold nothing) to 100".to_owned(),
                    ));
                }
                config.safety = Some(safety);
            }
            if let Some(notify) = part.notify {
                if let Some(first) = defined_in.insert("notify".to_owned(), source.name) {
                    problems.push(file_only(format!("`[notify]` is already set in {first}")));
                }
                config.notify = Some(notify);
            }
            if let Some(secrets) = part.secrets {
                if let Some(first) = defined_in.insert("secrets".to_owned(), source.name) {
                    problems.push(file_only(format!("`[secrets]` is already set in {first}")));
                }
                config.secrets = Some(secrets);
            }
            for (name, provider) in part.secret_provider {
                if let Some(first) =
                    defined_in.insert(format!("secret_provider.{name}"), source.name)
                {
                    problems.push(file_only(format!(
                        "secret provider `{name}` is already defined in {first}"
                    )));
                }
                config.secret_provider.insert(name, provider);
            }
            for (id, plugin) in part.plugin {
                if let Some(first) = defined_in.insert(format!("plugin.{id}"), source.name) {
                    problems.push(file_only(format!(
                        "plugin `{id}` is already defined in {first}"
                    )));
                }
                config.plugin.insert(id, plugin);
            }
            for (id, dest) in part.destination {
                if let Some(first) = defined_in.insert(format!("destination.{id}"), source.name) {
                    problems.push(file_only(format!(
                        "destination `{id}` is already defined in {first}"
                    )));
                }
                if let Err(problem) = dest.storage(home) {
                    problems.push(file_only(format!("destination `{id}`: {problem}")));
                }
                config.destination.insert(id, dest);
            }
            for (id, plan) in part.plan {
                if let Some(first) = defined_in.insert(format!("plan.{id}"), source.name) {
                    problems.push(file_only(format!(
                        "plan `{id}` is already defined in {first}"
                    )));
                }
                if plan.retention == Some(Retention::default()) {
                    problems.push(file_only(format!(
                        "plan `{id}`: the retention keeps nothing; set at least one of last, \
                         hourly, daily, weekly, monthly or yearly"
                    )));
                }
                config.plan.insert(id, plan);
            }
            let lines = array_lines(source.text, "rule");
            for (index_in_file, rule) in part.rule.into_iter().enumerate() {
                rule_origins.push(RuleOrigin {
                    at: Origin {
                        file: source.name.to_owned(),
                        line: lines.get(index_in_file).copied().unwrap_or(1),
                    },
                    index_in_file,
                });
                config.rule.push(rule);
            }
            let lines = array_lines(source.text, "test");
            for (index_in_file, test) in part.test.into_iter().enumerate() {
                test_origins.push(Origin {
                    file: source.name.to_owned(),
                    line: lines.get(index_in_file).copied().unwrap_or(1),
                });
                config.test.push(test);
            }
            let lines = array_lines(source.text, "receive");
            for (index_in_file, receive) in part.receive.into_iter().enumerate() {
                receive_origins.push(Origin {
                    file: source.name.to_owned(),
                    line: lines.get(index_in_file).copied().unwrap_or(1),
                });
                config.receive.push(receive);
            }
        }

        let mut scheme_owners: BTreeMap<String, String> = BTreeMap::new();
        for (name, provider) in &config.secret_provider {
            let scheme = provider.effective_scheme().to_owned();
            if let Some(first) = scheme_owners.insert(scheme.clone(), name.clone()) {
                problems.push(Diagnostic {
                    origin: None,
                    message: format!(
                        "secret provider `{name}` uses scheme `{scheme}://`, which is already \
                         used by `{first}`; set a distinct `scheme` on one of them"
                    ),
                });
            }
        }

        for (id, dest) in &config.destination {
            if let Some(volume) = &dest.volume
                && (!volume.valid()
                    || !matches!(
                        dest.storage(home),
                        Ok(Storage::Local { path }) if sietch_rules::is_within(&path, &volume.mount)
                    ))
            {
                problems.push(Diagnostic {
                    origin: None,
                    message: format!(
                        "destination `{id}` needs a valid filesystem UUID and a local path inside its mount"
                    ),
                });
            }
            let p = dest.plugin.as_str();
            if !matches!(p, "local" | "gdrive" | "b2") && !config.plugin.contains_key(&dest.plugin)
            {
                problems.push(Diagnostic {
                    origin: None,
                    message: format!(
                        "destination `{id}`: storage plugin `{p}` is not configured; install and \
                         enable it with `sietch plugin install`"
                    ),
                });
            }
        }

        for (id, plan) in &config.plan {
            if plan.source_volume.as_ref().is_some_and(|v| !v.valid()) {
                problems.push(Diagnostic {
                    origin: None,
                    message: format!(
                        "plan `{id}` needs a valid source filesystem UUID and absolute mount"
                    ),
                });
            }
            if !config.destination.contains_key(&plan.destination) {
                problems.push(Diagnostic {
                    origin: None,
                    message: format!(
                        "plan `{id}` uses unknown destination `{}`",
                        plan.destination
                    ),
                });
            }
        }

        let plans: Vec<PlanId> = config.plan.keys().cloned().collect();
        let engine = match Engine::new(config.rule.clone(), &plans, home) {
            Ok(engine) => Some(engine),
            Err(rule_problems) => {
                for problem in rule_problems {
                    let rule = config.rule.get(problem.rule);
                    let label = match rule.and_then(|r| r.name.as_ref()) {
                        Some(name) => format!("rule #{} `{name}`", problem.rule + 1),
                        None => format!("rule #{}", problem.rule + 1),
                    };
                    problems.push(Diagnostic {
                        origin: rule_origins.get(problem.rule).map(|o| o.at.clone()),
                        message: format!("{label}: {}", problem.message),
                    });
                }
                None
            }
        };

        let mut tests = Vec::with_capacity(config.test.len());
        for (idx, spec) in config.test.iter().enumerate() {
            match RuleTest::new(spec.clone(), &plans, home) {
                Ok(test) => tests.push(test),
                Err(test_problems) => {
                    let label = test_label(idx, spec);
                    for message in test_problems {
                        problems.push(Diagnostic {
                            origin: test_origins.get(idx).cloned(),
                            message: format!("{label}: {message}"),
                        });
                    }
                }
            }
        }

        let mut receives: Vec<Receive> = Vec::with_capacity(config.receive.len());
        for (idx, spec) in config.receive.iter().enumerate() {
            let mut problem = |message: String| {
                problems.push(Diagnostic {
                    origin: receive_origins.get(idx).cloned(),
                    message: format!("receive `{}`: {message}", spec.name),
                });
            };
            match Receive::new(spec.clone(), home) {
                Ok(receive) => {
                    if receives.iter().any(|r| r.name() == receive.name()) {
                        problem("another receive has this name".to_owned());
                    } else if let Some(other) = receives.iter().find(|r| r.overlaps(&receive)) {
                        problem(format!(
                            "its copies would go where `{}`'s go; give it a folder of its own",
                            other.name()
                        ));
                    }
                    receives.push(receive);
                }
                Err(message) => problem(message),
            }
        }

        match engine {
            Some(engine) if problems.is_empty() => Ok(Loaded {
                config,
                rule_origins,
                engine,
                tests,
                test_origins,
                receives,
                receive_origins,
            }),
            _ => Err(Diagnostics(problems)),
        }
    }

    /// Parses and validates a single document.
    pub fn from_toml(input: &str, home: &str) -> Result<Loaded, Diagnostics> {
        Self::load(
            &[Source {
                name: "sietch.toml",
                text: input,
            }],
            home,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: &str = "/home/u";

    const BASE: &str = r#"
[destination.drive]
plugin = "local"
path = "/backups"
password = "op://sietch/restic-laptop-drive/password"

[plan.drive-hourly]
destination = "drive"
schedule = "hourly"

[[rule]]
name = "documents"
match = "glob:~/Documents/**"
action = "include"
to = ["drive-hourly"]
"#;

    fn messages(err: &Diagnostics) -> Vec<String> {
        err.0.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn parses_and_validates_minimal_config() {
        let loaded = Config::from_toml(BASE, HOME).unwrap();
        assert_eq!(loaded.config.destination.len(), 1);
        assert_eq!(loaded.config.plan.len(), 1);
        assert_eq!(loaded.config.rule.len(), 1);
        assert!(loaded.config.rule[0].enabled);
        assert_eq!(loaded.rule_origins[0].at.line, 11);
        assert_eq!(loaded.engine.roots().paths, ["/home/u/Documents"]);
    }

    #[test]
    fn rule_problems_point_at_file_and_line() {
        let input = format!(
            "{BASE}\n[[rule]]\nmatch = \"re:(\"\naction = \"exclude\"\n\n[[rule]]\nname = \"x\"\nmatch = \"name:a\"\naction = \"include\"\nto = [\"missing-plan\"]\n"
        );
        let err = Config::from_toml(&input, HOME).unwrap_err();
        let got = messages(&err);
        assert_eq!(got.len(), 2, "{got:?}");
        assert!(
            got[0] == "sietch.toml:17: rule #2: invalid matcher `re:(`: unclosed group",
            "{}",
            got[0]
        );
        assert_eq!(
            got[1],
            "sietch.toml:21: rule #3 `x`: unknown plan `missing-plan`"
        );
    }

    #[test]
    fn receive_problems_point_at_file_and_line() {
        let input = format!(
            "{BASE}\n[[receive]]\nname = \"photos\"\nfrom = \"desk\"\nmatch = \"glob:/home/d/Pictures/**\"\ninto = \"~/Photos\"\n\n[[receive]]\nname = \"more\"\nfrom = \"desk\"\nmatch = \"glob:/home/d/More/**\"\ninto = \"~/Photos/more\"\n\n[[receive]]\nname = \"photos\"\nfrom = \"desk\"\nmatch = \"marker:.git\"\ninto = \"~/Git\"\n"
        );
        let got = messages(&Config::from_toml(&input, HOME).unwrap_err());
        assert_eq!(
            got,
            [
                "sietch.toml:23: receive `more`: its copies would go where `photos`'s go; give it \
                 a folder of its own",
                "sietch.toml:29: receive `photos`: `marker:.git`: `marker:` and `gitignored` need \
                 the other device's disk, which only its own rules can use",
            ]
        );
    }

    #[test]
    fn rejects_duplicate_rule_names() {
        let input = r#"
[[rule]]
name = "build output"
match = "name:target"
action = "exclude"

[[rule]]
name = "build output"
match = "name:node_modules"
action = "exclude"
"#;
        let err = Config::from_toml(input, HOME).unwrap_err();
        assert_eq!(
            messages(&err),
            ["sietch.toml:7: rule #2 `build output`: another rule is already named `build output`"]
        );
    }

    #[test]
    fn syntax_and_schema_errors_have_lines() {
        let err = Config::from_toml("[[rule]]\nmatch = \"name:a\"\nacton = \"include\"\n", HOME)
            .unwrap_err();
        let got = messages(&err);
        assert!(
            got[0].starts_with("sietch.toml:3: unknown field `acton`"),
            "{got:?}"
        );

        let err = Config::from_toml("[[rule]\n", HOME).unwrap_err();
        assert!(messages(&err)[0].starts_with("sietch.toml:1:"));
    }

    #[test]
    fn loads_tests_with_their_lines() {
        let input = format!(
            "{BASE}\n[[test]]\npath = \"~/Documents/a.txt\"\nexpect = \"include\"\nto = [\"drive-hourly\"]\n\n[[test]]\nname = \"bad\"\npath = \"relative\"\nexpect = \"exclude\"\n"
        );
        let err = Config::from_toml(&input, HOME).unwrap_err();
        assert_eq!(
            messages(&err),
            ["sietch.toml:22: test #2 `bad`: path `relative` must start with `/` or `~/`"]
        );
        let input = input.replace("\"relative\"", "\"/tmp/x\"");
        let loaded = Config::from_toml(&input, HOME).unwrap();
        assert_eq!(loaded.tests.len(), 2);
        assert_eq!(loaded.test_origins[0].line, 17);
    }

    #[test]
    fn rejects_unknown_destination() {
        let input = "[plan.p]\ndestination = \"nowhere\"\nschedule = \"hourly\"\n";
        let err = Config::from_toml(input, HOME).unwrap_err();
        assert_eq!(
            messages(&err),
            ["plan `p` uses unknown destination `nowhere`"]
        );
    }

    #[test]
    fn merges_files_in_order() {
        let extra = r#"
[[rule]]
name = "build output"
match = "name:target"
action = "exclude"
"#;
        let loaded = Config::load(
            &[
                Source {
                    name: "sietch.toml",
                    text: BASE,
                },
                Source {
                    name: "conf.d/10-build.toml",
                    text: extra,
                },
            ],
            HOME,
        )
        .unwrap();
        assert_eq!(loaded.config.rule.len(), 2);
        assert_eq!(
            loaded.rule_origins[1].at.to_string(),
            "conf.d/10-build.toml:2"
        );
        assert_eq!(loaded.rule_origins[1].index_in_file, 0);

        let err = Config::load(
            &[
                Source {
                    name: "sietch.toml",
                    text: BASE,
                },
                Source {
                    name: "conf.d/dup.toml",
                    text: "[plan.drive-hourly]\ndestination = \"drive\"\nschedule = \"daily\"\n",
                },
            ],
            HOME,
        )
        .unwrap_err();
        assert_eq!(
            messages(&err),
            ["conf.d/dup.toml:1: plan `drive-hourly` is already defined in sietch.toml"]
        );
    }

    #[test]
    fn the_device_id_is_set_once() {
        assert_eq!(
            Config::from_toml(BASE, HOME).unwrap().config.device.id,
            None
        );
        let named = format!("[device]\nid = \"laptop\"\n{BASE}");
        let loaded = Config::from_toml(&named, HOME).unwrap();
        assert_eq!(loaded.config.device.id.unwrap().as_ref(), "laptop");

        let err = Config::load(
            &[
                Source {
                    name: "sietch.toml",
                    text: &named,
                },
                Source {
                    name: "conf.d/device.toml",
                    text: "[device]\nid = \"desk\"\n",
                },
            ],
            HOME,
        )
        .unwrap_err();
        assert_eq!(
            messages(&err),
            ["conf.d/device.toml:1: the device id is already set in sietch.toml"]
        );
        let err = Config::from_toml("[device]\nid = \"Not A Slug\"\n", HOME).unwrap_err();
        assert!(messages(&err)[0].contains("device id"), "{err:?}");
    }

    #[test]
    fn local_destinations_need_an_absolute_path() {
        let dest = |extra: &str| {
            Config::from_toml(
                &format!("[destination.d]\nplugin = \"local\"\npassword = \"env://P\"\n{extra}"),
                HOME,
            )
        };
        let loaded = dest("path = \"~/backups/../sietch\"").unwrap();
        let storage = loaded
            .config
            .destination
            .values()
            .next()
            .unwrap()
            .storage(HOME);
        assert_eq!(
            storage,
            Ok(Storage::Local {
                path: "/home/u/sietch".to_owned()
            })
        );

        let problem = |extra: &str| messages(&dest(extra).unwrap_err());
        assert_eq!(
            problem(""),
            ["sietch.toml:1: destination `d`: the `local` plugin needs a `path`"]
        );
        assert_eq!(
            problem("path = \"backups\""),
            [
                "sietch.toml:1: destination `d`: `path` must be absolute or start with `~/`, not `backups`"
            ]
        );
        assert_eq!(
            problem("path = \"/b\"\nbucket = \"x\""),
            ["sietch.toml:1: destination `d`: the `local` plugin has no setting `bucket`"]
        );
    }

    #[test]
    fn b2_destinations_validate_bucket_key_and_secret_and_unknown_plugins_require_config() {
        let ok = Config::from_toml(
            "[destination.offsite]\nplugin = \"b2\"\nbucket = \"my-backups\"\nkey_id = \"005abc\"\napp_key = \"keychain://b2-key\"\n",
            HOME,
        )
        .unwrap();
        let storage = ok.config.destination[&DestinationId::new("offsite").unwrap()]
            .storage(HOME)
            .unwrap();
        let Storage::B2(b2) = &storage else {
            panic!("{storage:?}");
        };
        assert_eq!(b2.bucket, "my-backups");
        assert_eq!(b2.prefix, B2_PREFIX);
        assert_eq!(b2.key_id, "005abc");
        assert_eq!(storage.secrets().len(), 1);

        let err = Config::from_toml(
            "[destination.s3]\nplugin = \"custom-s3\"\nbucket = \"x\"\n",
            HOME,
        )
        .unwrap_err();
        assert!(
            messages(&err)[0].contains("storage plugin `custom-s3` is not configured"),
            "{:?}",
            messages(&err)
        );
    }

    #[test]
    fn a_drive_destination_names_its_client_and_secrets() {
        let config = Config::from_toml(
            "[destination.drive]\nplugin = \"gdrive\"\nclient_id = \"id.apps\"\nclient_secret = \"op://v/drive/secret\"\n",
            HOME,
        )
        .unwrap();
        let storage = config.config.destination[&DestinationId::new("drive").unwrap()]
            .storage(HOME)
            .unwrap();
        let Storage::Gdrive(drive) = &storage else {
            panic!("{storage:?}");
        };
        assert_eq!(drive.folder, GDRIVE_FOLDER);
        assert_eq!(drive.token, None, "not signed in yet");
        assert_eq!(storage.secrets().len(), 1);

        let problem = |settings: &str| {
            messages(
                &Config::from_toml(
                    &format!("[destination.d]\nplugin = \"gdrive\"\n{settings}"),
                    HOME,
                )
                .unwrap_err(),
            )
        };
        assert_eq!(
            problem("client_secret = \"env://S\""),
            [
                "sietch.toml:1: destination `d`: the `gdrive` plugin needs a `client_id`: the OAuth client sietch signs in as"
            ]
        );
        assert_eq!(
            problem("client_id = \"i\"\nclient_secret = \"plain text\""),
            [
                "sietch.toml:1: destination `d`: `client_secret` must be a secret reference: invalid secret reference `plain text`: must include a `scheme://` prefix"
            ]
        );
        assert_eq!(
            problem("client_id = \"i\"\nclient_secret = \"env://S\"\nfolder = \"a/b\""),
            [
                "sietch.toml:1: destination `d`: `folder` must be one folder name, without `/`, `\\` or `'`, not `a/b`"
            ]
        );
    }

    #[test]
    fn plans_keep_what_their_retention_says() {
        let dest =
            "[destination.usb]\nplugin = \"local\"\npath = \"/usb\"\npassword = \"env://P\"\n";
        let config = Config::from_toml(
            &format!(
                "{dest}[plan.daily]\ndestination = \"usb\"\nschedule = \"daily\"\n\
                 retention = {{ last = 3, daily = 7 }}\n"
            ),
            HOME,
        )
        .unwrap();
        let plan = &config.config.plan[&PlanId::new("daily").unwrap()];
        assert_eq!(
            plan.retention,
            Some(Retention {
                last: Some(3),
                daily: Some(7),
                ..Retention::default()
            })
        );

        let err = Config::from_toml(
            &format!(
                "{dest}[plan.daily]\ndestination = \"usb\"\nschedule = \"daily\"\nretention = {{}}\n"
            ),
            HOME,
        )
        .unwrap_err();
        assert_eq!(
            messages(&err),
            [
                "sietch.toml:1: plan `daily`: the retention keeps nothing; set at least one of last, hourly, daily, weekly, monthly or yearly"
            ]
        );
    }

    #[test]
    fn plans_have_schedules_and_conditions() {
        let dest =
            "[destination.usb]\nplugin = \"local\"\npath = \"/mnt/usb\"\npassword = \"env://PW\"\n";
        let loaded = Config::from_toml(
            &format!(
                "{dest}[plan.daily]\ndestination = \"usb\"\nschedule = \"daily 03:00\"\nwhen = {{ ac_power = true }}\n"
            ),
            HOME,
        )
        .unwrap();
        let plan = &loaded.config.plan[&PlanId::new("daily").unwrap()];
        assert_eq!(plan.schedule.to_string(), "daily 03:00");
        assert_eq!(plan.when.ac_power, Some(true));

        let err = Config::from_toml(
            &format!("{dest}[plan.daily]\ndestination = \"usb\"\nschedule = \"often\"\n"),
            HOME,
        )
        .unwrap_err();
        let shown = messages(&err);
        assert_eq!(shown.len(), 1);
        assert!(
            shown[0].starts_with("sietch.toml:7: invalid schedule `often`"),
            "{shown:?}"
        );
    }
}
