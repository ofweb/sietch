//! The one protocol between the daemon and everything that talks to it: the
//! CLI over a unix socket, and the web UI over HTTP.
//!
//! On the socket, a client sends one [`Envelope`] as a JSON line; the daemon
//! answers with any number of [`Reply::Event`] lines, then one final
//! [`Reply::Done`] or [`Reply::Error`] line. Over HTTP, `POST /api/request`
//! takes the same envelope and answers with the final reply, and the
//! `/api/events` WebSocket sends [`Change`]s.

mod catalog;
pub use catalog::{LocalEntry, LocalFiles, LocalState, LocationStatus};
mod changes;
mod devices;
mod doctor;
mod inbox;
mod onboarding;
mod plugins;
mod receiving;
mod results;
mod rules;
mod secrets;
#[cfg(feature = "ts")]
mod typescript;
mod views;

use serde::{Deserialize, Serialize};
use sietch_sched::{JobKind, Move};
use std::collections::BTreeMap;

use sietch_types::{DestinationId, DeviceId, JobId, JobPriority, PlanId, PluginId, SecretRef};

pub use catalog::{
    CatalogEntry, Comparison, DestinationSync, DeviceSync, Difference, FileDifference, FileVersion,
    HeldRun, RunView,
};
pub use changes::Change;
pub use devices::{ConfigFileView, ConfigView, DeviceView, DevicesView};
pub use doctor::{
    ConfigHealth, CredsHealth, CredsStatus, DaemonHealth, DoctorView, SystemdHealth, ToolCheck,
    UnitState, format_uptime, redact_home,
};
pub use inbox::{Alert, AlertKind, InboxItem, InboxView};
pub use onboarding::{
    InviteDestinationView, InviteSecretCheck, JoinInspectView, PasswordChange, PendingSecretAction,
    PendingSecretResult, RecoveryItem, RecoverySource, RecoverySummaryView, RecoveryTier,
    SignInAction, SignInStatusView,
};
pub use plugins::{
    PluginGuideView, PluginMutationView, PluginPrereqView, PluginTestView, PluginView, PluginsView,
};
pub use receiving::{InTheWay, InTheWayReason, ReceiveSummary, ReceiveView, ReceivesView};
pub use results::{
    BackupSummary, CleanupSummary, DumpFormat, DumpSummary, RestoreSummary, SnapshotInfo,
};
pub use rules::{
    Checked, ConfigChange, ConfigText, EngineAnswer, EngineCall, ExplainView, Problem, RuleEdit,
    RuleRow, TestRow, WrittenAt,
};
pub use secrets::{
    DebugEntry, RedactedEnv, SecretHealthStatus, SecretHealthView, SecretProviderView,
    SecretTestOutcome, SecretTestView, SecretsView, VaultView, WireSecret, format_debug_markdown,
};
#[cfg(feature = "ts")]
pub use typescript::typescript;
pub use views::{
    CheckSummary, DestinationView, Failure, JobResult, JobState, JobView, PlanCleanup, PlanView,
    ProgressView, QueueView, RunSummary, StatusView, Unreadable,
};

/// The protocol version. A client and daemon with different versions refuse
/// each other, so an upgraded binary never misreads an old daemon.
pub const PROTOCOL: u32 = 1;

/// A request as sent: the protocol version and the request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Envelope {
    pub protocol: u32,
    pub request: Request,
}

/// Everything a client can ask of the daemon. Every variant has a CLI
/// command; a test in `sietch-cli` checks it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "request", rename_all = "snake_case")]
pub enum Request {
    /// Each plan: its last run, its next run and what it waits for. For
    /// another device, as its records and settings say.
    Status {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        device: Option<DeviceId>,
    },
    /// Running and waiting jobs, and recently finished ones.
    Queue,
    /// Adds a job. With `wait`, progress follows as events until it ends.
    Enqueue {
        job: JobKind,
        /// Instead of the job's own priority.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        priority: Option<JobPriority>,
        #[serde(default)]
        wait: bool,
    },
    /// Follows a job's progress until it ends.
    Wait {
        job: JobId,
    },
    Move {
        job: JobId,
        to: Move,
    },
    /// Changes one job's priority, not its plan's.
    Prioritize {
        job: JobId,
        priority: JobPriority,
    },
    Cancel {
        job: JobId,
    },
    /// Queues a finished job's work again.
    Retry {
        job: JobId,
    },
    Pause,
    Resume,
    /// Configured destinations, and whether each is reachable.
    DestList,
    /// Creates the repository in a destination.
    DestInit {
        destination: DestinationId,
        #[serde(default)]
        new_chunker_params: bool,
    },
    /// Adds a destination to the config: a storage plugin and its
    /// settings, which the plugin checks.
    DestAdd {
        destination: DestinationId,
        plugin: PluginId,
        #[serde(default)]
        settings: BTreeMap<String, String>,
        /// Without one, the device derives its own.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        password: Option<SecretRef>,
    },
    /// Removes a destination from the config; its repository stays.
    DestRemove {
        destination: DestinationId,
    },
    Snapshots {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        plan: Option<PlanId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        destination: Option<DestinationId>,
        /// Another device's snapshots, read with the key it sealed for this
        /// one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        device: Option<DeviceId>,
    },
    /// The password that opens a device's repository in a destination, for
    /// plain restic: this device's own, or the read key another device
    /// sealed for it.
    DestPassword {
        destination: DestinationId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        device: Option<DeviceId>,
    },
    /// Reads every device's new records from the destinations, and writes
    /// this device's.
    Sync,
    /// What a folder holds in the latest runs, or in one run, from the
    /// catalog.
    Ls {
        /// Absolute; `/` if not given.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        plan: Option<PlanId>,
        /// This device if not given.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        device: Option<DeviceId>,
        /// What this run held, instead of each plan's latest.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        run: Option<u64>,
    },
    /// A device's runs from the catalog, newest first.
    Runs {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        plan: Option<PlanId>,
        /// This device if not given.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        device: Option<DeviceId>,
    },
    /// Releases one of this device's held runs: cleanup goes by the plan's
    /// retention again, and its alert is resolved.
    RunRelease {
        run: u64,
    },
    /// What changed below `path` (or in that one file) between two runs of
    /// a plan, from the catalog.
    Compare {
        path: String,
        from: u64,
        to: u64,
        /// This device if not given.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        device: Option<DeviceId>,
    },
    /// Writes a file as it was, or a folder as an archive, to `to` on this
    /// computer, read from the destination.
    Dump {
        /// An id, the start of one, or `latest`.
        snapshot: String,
        path: String,
        /// The file to write: absolute, or below the home folder with `~/`.
        to: String,
        #[serde(default)]
        format: DumpFormat,
        /// Another device's snapshot, read with the key it gave this one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        device: Option<DeviceId>,
        /// Where the snapshot is [default: the only destination].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        destination: Option<DestinationId>,
    },
    /// Every version of a path the catalog knows.
    History {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        plan: Option<PlanId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        device: Option<DeviceId>,
    },
    /// Makes an invite for a new device to pair with this one. Any device
    /// can invite.
    Invite {
        device: DeviceId,
    },
    /// Pairs with the device that made an invite: names this device as the
    /// invite says and adds its destinations, each with a repository of
    /// this device's own.
    Join {
        /// The invite's text, as `sietch invite` wrote it.
        invite: String,
        /// Where a destination is on this computer, when not where the
        /// invite says.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        paths: BTreeMap<DestinationId, String>,
        /// How this computer gets a destination's password, when not as
        /// the invite says.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        passwords: BTreeMap<DestinationId, SecretRef>,
    },
    /// Every device this one is paired with, and when each was last heard
    /// from.
    Devices,
    /// Unpairs a device, from any device: its records from now on don't
    /// count anywhere, and the read keys every device sealed for it go.
    DeviceRemove {
        device: DeviceId,
    },
    /// A device's config files; this device's if not given.
    ConfigShow {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        device: Option<DeviceId>,
    },
    /// Replaces, or adds, this device's config files, if the config still
    /// loads with them and no rule test fails that didn't before. Another
    /// device's settings are its own: they can be seen, not changed.
    ConfigSet {
        /// Each file's whole new text; files not named stay as they are.
        files: Vec<ConfigText>,
        /// What the change does, for the history: `Edited rules`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        summary: Option<String>,
    },
    /// The changes sietch made to this device's config, newest first.
    ConfigHistory,
    /// Puts this device's config files back as they were before `change`,
    /// which is itself a change that can be reverted.
    ConfigRevert {
        change: u64,
        #[serde(default)]
        #[cfg_attr(feature = "ts", ts(optional = nullable))]
        latest_only: Option<bool>,
    },
    /// Without a revision, preview the rule. With it, apply the reviewed edit.
    Protect {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        new_destination: Option<DestinationId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        schedule: Option<String>,
        plan: PlanId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        revision: Option<String>,
    },
    /// Compare current selection with the latest saved versions.
    Changes {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        filter: Option<LocalState>,
        #[serde(default)]
        offset: usize,
    },
    /// Compare a local file with the plan's latest snapshot byte for byte.
    VerifyFile {
        path: String,
        plan: PlanId,
    },
    /// Discover a filesystem and optionally apply a reviewed association.
    EnrollDrive {
        mount: String,
        target: String,
        destination: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        split: Option<PlanId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        revision: Option<String>,
    },
    /// One page of live files and their latest saved copies.
    LocalFiles {
        folder: String,
        #[serde(default)]
        offset: usize,
    },
    /// What the rules pick on this computer: the tree below each of
    /// `paths` (every rule's starting folder if none), for one plan or all,
    /// with `files` standing in for the config files they name.
    Preview {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        paths: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        plan: Option<PlanId>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        files: Vec<ConfigText>,
    },
    /// Every rule that matches a path on this computer, and what won, with
    /// `files` standing in for the config files they name.
    Explain {
        path: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        files: Vec<ConfigText>,
    },
    /// Adds a plan to this device's config, going to `destination` on
    /// `schedule`, with a rule including each of `folders` in it.
    PlanAdd {
        plan: PlanId,
        destination: DestinationId,
        /// As in the config: `hourly`, `daily 03:00`, `manual`, ...
        schedule: String,
        /// Such as `~/Documents`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        folders: Vec<String>,
    },
    /// Copies of other devices' files kept on this one, and how they are.
    ReceiveList,
    /// Adds a receive to this device's config: copies of what `matcher`
    /// picks among `from`'s files, kept up to date in `into`.
    ReceiveAdd {
        name: String,
        from: DeviceId,
        /// Starting from one folder of `from`'s, like
        /// `glob:/home/anna/Pictures/**`.
        #[serde(rename = "match")]
        matcher: sietch_rules::MatcherSpec,
        /// The folder here that takes the place of the one the match starts
        /// from: absolute, or below `~/`.
        into: String,
    },
    /// Takes a receive out of the config. Its copies are deleted, unless
    /// `keep`: then they stay as ordinary files of this device's.
    ReceiveRemove {
        name: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        keep: bool,
    },
    /// What needs looking at, on every device.
    Inbox,
    /// A link that signs a browser in to the web UI, once, for a few
    /// minutes.
    UiLink,
    /// System health and redacted diagnostics as seen by the daemon.
    Doctor,
    /// Lists configured secret providers, OS credential store health, and
    /// stored credential names (never values).
    SecretsList,
    /// Configures or updates a secret provider (sealing any submitted token
    /// into `keychain://` and writing only its reference to config).
    SecretSetup {
        name: String,
        kind: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        token: Option<WireSecret>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        token_ref: Option<SecretRef>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        vault: Option<String>,
        #[serde(default)]
        writable: bool,
        #[serde(default)]
        make_default: bool,
    },
    /// Sets the default secret provider (`keychain` or a configured provider).
    SecretDefault {
        provider: String,
    },
    /// Seals a secret into this computer's native OS credential store
    /// (`keychain://<name>`).
    SecretStore {
        name: String,
        value: WireSecret,
    },
    /// Runs a live health check on a secret provider (or the OS store / all).
    SecretHealth {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provider: Option<String>,
    },
    /// Resolves any secret reference through the daemon, returning only byte
    /// length, timing, and redacted debug logs.
    SecretTest {
        reference: SecretRef,
    },
    /// Removes a configured secret provider or a stored OS credential.
    SecretRemove {
        name: String,
        #[serde(default)]
        credential: bool,
    },
    /// Returns the embedded Markdown setup guide for a destination plugin.
    DestGuide {
        plugin: PluginId,
    },
    /// Updates settings or secret references on an existing destination
    /// without hand-editing `sietch.toml`.
    DestSet {
        destination: DestinationId,
        #[serde(default)]
        settings: BTreeMap<String, String>,
        #[serde(default)]
        password: PasswordChange,
    },
    /// Starts or polls an in-flow Google OAuth loopback sign-in session.
    DestSignIn(SignInAction),
    /// Manages short-lived in-memory secrets during onboarding (generate,
    /// stage, save to writable store, reveal once, or verify exact match).
    PendingSecret(PendingSecretAction),
    /// Summarizes where recovery-critical secrets and local logins live.
    RecoverySummary,
    /// Inspects a Join invite's secret schemes and tests references live
    /// without modifying config.
    JoinInspect {
        invite: String,
    },
    /// Lists all shipped and installed third-party WASM plugins with their
    /// capability grants, prerequisites, and onboarding fields.
    PluginList,
    /// Installs a third-party plugin from a pinned git URL (`git+https://...#<ref>`)
    /// or local dev folder (`dev: true`), awaiting explicit capability approval.
    PluginInstall {
        source: String,
        #[serde(default)]
        dev: bool,
    },
    /// Enables a plugin and records its explicitly approved capability grants.
    PluginEnable {
        plugin: PluginId,
        #[serde(default)]
        approve_grants: bool,
        /// Optional snapshot of the capabilities reviewed in the UI; if the
        /// plugin's manifest changed on disk since review, enable is refused.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_grants: Option<sietch_plugin::Capabilities>,
    },
    /// Disables a plugin without removing it from the binary or disk.
    PluginDisable {
        plugin: PluginId,
    },
    /// Updates an installed third-party plugin from its pinned source; blocks
    /// execution if capabilities expanded until explicitly re-approved.
    PluginUpdate {
        plugin: PluginId,
    },
    /// Removes an installed third-party plugin and its config entry.
    PluginRemove {
        plugin: PluginId,
    },
    /// Returns the embedded Markdown setup guide for any plugin.
    PluginGuide {
        plugin: PluginId,
    },
    /// Runs a live sandboxed health check on a plugin with host-captured
    /// redacted diagnostics.
    PluginTest {
        plugin: PluginId,
        #[serde(default)]
        settings: BTreeMap<String, String>,
    },
}

impl Request {
    /// Every request's name. The CLI's parity test checks each one has a
    /// command; a new request must be added here, or [`Request::name`]
    /// doesn't compile.
    pub const NAMES: &[&str] = &[
        "status",
        "queue",
        "enqueue",
        "wait",
        "move",
        "prioritize",
        "cancel",
        "retry",
        "pause",
        "resume",
        "dest_list",
        "dest_init",
        "dest_add",
        "dest_remove",
        "dest_password",
        "snapshots",
        "sync",
        "ls",
        "runs",
        "run_release",
        "compare",
        "dump",
        "history",
        "invite",
        "join",
        "devices",
        "device_remove",
        "config_show",
        "config_set",
        "config_history",
        "config_revert",
        "protect",
        "changes",
        "verify_file",
        "enroll_drive",
        "local_files",
        "preview",
        "explain",
        "plan_add",
        "receive_list",
        "receive_add",
        "receive_remove",
        "inbox",
        "ui_link",
        "doctor",
        "secrets_list",
        "secret_setup",
        "secret_default",
        "secret_store",
        "secret_health",
        "secret_test",
        "secret_remove",
        "dest_guide",
        "dest_set",
        "dest_sign_in",
        "pending_secret",
        "recovery_summary",
        "join_inspect",
        "plugin_list",
        "plugin_install",
        "plugin_enable",
        "plugin_disable",
        "plugin_update",
        "plugin_remove",
        "plugin_guide",
        "plugin_test",
    ];

    pub const fn name(&self) -> &'static str {
        match self {
            Self::Status { .. } => "status",
            Self::Queue => "queue",
            Self::Enqueue { .. } => "enqueue",
            Self::Wait { .. } => "wait",
            Self::Move { .. } => "move",
            Self::Prioritize { .. } => "prioritize",
            Self::Cancel { .. } => "cancel",
            Self::Retry { .. } => "retry",
            Self::Pause => "pause",
            Self::Resume => "resume",
            Self::DestList => "dest_list",
            Self::DestInit { .. } => "dest_init",
            Self::DestAdd { .. } => "dest_add",
            Self::DestRemove { .. } => "dest_remove",
            Self::Snapshots { .. } => "snapshots",
            Self::DestPassword { .. } => "dest_password",
            Self::Sync => "sync",
            Self::Ls { .. } => "ls",
            Self::Runs { .. } => "runs",
            Self::RunRelease { .. } => "run_release",
            Self::Compare { .. } => "compare",
            Self::Dump { .. } => "dump",
            Self::History { .. } => "history",
            Self::Invite { .. } => "invite",
            Self::Join { .. } => "join",
            Self::Devices => "devices",
            Self::DeviceRemove { .. } => "device_remove",
            Self::ConfigShow { .. } => "config_show",
            Self::ConfigSet { .. } => "config_set",
            Self::ConfigHistory => "config_history",
            Self::ConfigRevert { .. } => "config_revert",
            Self::Protect { .. } => "protect",
            Self::Changes { .. } => "changes",
            Self::VerifyFile { .. } => "verify_file",
            Self::EnrollDrive { .. } => "enroll_drive",
            Self::LocalFiles { .. } => "local_files",
            Self::Preview { .. } => "preview",
            Self::Explain { .. } => "explain",
            Self::PlanAdd { .. } => "plan_add",
            Self::ReceiveList => "receive_list",
            Self::ReceiveAdd { .. } => "receive_add",
            Self::ReceiveRemove { .. } => "receive_remove",
            Self::Inbox => "inbox",
            Self::UiLink => "ui_link",
            Self::Doctor => "doctor",
            Self::SecretsList => "secrets_list",
            Self::SecretSetup { .. } => "secret_setup",
            Self::SecretDefault { .. } => "secret_default",
            Self::SecretStore { .. } => "secret_store",
            Self::SecretHealth { .. } => "secret_health",
            Self::SecretTest { .. } => "secret_test",
            Self::SecretRemove { .. } => "secret_remove",
            Self::DestGuide { .. } => "dest_guide",
            Self::DestSet { .. } => "dest_set",
            Self::DestSignIn(_) => "dest_sign_in",
            Self::PendingSecret(_) => "pending_secret",
            Self::RecoverySummary => "recovery_summary",
            Self::JoinInspect { .. } => "join_inspect",
            Self::PluginList => "plugin_list",
            Self::PluginInstall { .. } => "plugin_install",
            Self::PluginEnable { .. } => "plugin_enable",
            Self::PluginDisable { .. } => "plugin_disable",
            Self::PluginUpdate { .. } => "plugin_update",
            Self::PluginRemove { .. } => "plugin_remove",
            Self::PluginGuide { .. } => "plugin_guide",
            Self::PluginTest { .. } => "plugin_test",
        }
    }
}

/// What a request gets back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "response", rename_all = "snake_case")]
pub enum Response {
    Status(StatusView),
    Queue(QueueView),
    /// The job that does the work: a new one, or the same work already
    /// waiting.
    Queued {
        job: JobView,
        already_waiting: bool,
    },
    /// A job that has ended, for `wait`.
    Finished {
        job: JobView,
    },
    Destinations {
        destinations: Vec<DestinationView>,
    },
    Initialised {
        destination: DestinationId,
        location: String,
        version: u32,
        chunker_polynomial: String,
        /// The destination whose chunker settings it reuses.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        chunker_params_from: Option<DestinationId>,
    },
    /// The config was changed: the file that was edited.
    ConfigChanged {
        file: String,
    },
    Snapshots {
        snapshots: Vec<views::ListedSnapshot>,
        /// Destinations that couldn't be read; the others' snapshots are
        /// still listed.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        problems: Vec<Failure>,
    },
    Synced {
        destinations: Vec<DestinationSync>,
    },
    Listing {
        device: DeviceId,
        path: String,
        entries: Vec<CatalogEntry>,
    },
    History {
        device: DeviceId,
        path: String,
        versions: Vec<FileVersion>,
    },
    Runs {
        device: DeviceId,
        runs: Vec<RunView>,
    },
    /// A held run, now released.
    Released {
        run: RunView,
    },
    Compared(Comparison),
    Dumped(DumpSummary),
    /// An invite's text, to be written to a file and taken to the device.
    Invited {
        device: DeviceId,
        invite: String,
    },
    /// This device joined: the config file changed, and the device that
    /// invited it.
    Joined {
        device: DeviceId,
        inviter: DeviceId,
        file: String,
    },
    Password {
        destination: DestinationId,
        device: DeviceId,
        /// Where the repository is, for `restic -r`.
        location: String,
        password: String,
    },
    Devices(DevicesView),
    Config(ConfigView),
    /// The change `config_set` or `config_revert` made.
    ConfigSaved(ConfigChange),
    ConfigHistory {
        changes: Vec<ConfigChange>,
    },
    ProtectionPreview {
        selected_paths: usize,
        sample: Vec<String>,
        revision: String,
        explanation: sietch_rules::Explanation,
        folder: bool,
        destination: DestinationId,
        schedule: String,
        retention: String,
        overrides_exclusion: bool,
    },
    FileVerified {
        equal: bool,
        run: u64,
    },
    DrivePreview {
        mount: String,
        uuid: String,
        affected: usize,
        revision: String,
    },
    LocalFiles(LocalFiles),
    Preview(sietch_rules::PreviewView),
    Explained(ExplainView),
    Inbox(InboxView),
    Receives(ReceivesView),
    UiLink {
        url: String,
    },
    Doctor(DoctorView),
    Secrets(SecretsView),
    SecretSetupResult {
        file: String,
        provider: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        token_ref: Option<SecretRef>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        logs: Vec<DebugEntry>,
        markdown: String,
    },
    SecretStored {
        reference: SecretRef,
        bytes: u32,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        logs: Vec<DebugEntry>,
        markdown: String,
    },
    SecretHealth(SecretHealthView),
    SecretTest(SecretTestView),
    SecretRemoved {
        name: String,
        credential: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file: Option<String>,
    },
    DestGuide {
        plugin: PluginId,
        markdown: String,
    },
    SignInStatus(SignInStatusView),
    PendingSecret(PendingSecretResult),
    RecoverySummary(RecoverySummaryView),
    JoinInspect(JoinInspectView),
    Plugins(PluginsView),
    PluginUpdated(PluginMutationView),
    PluginRemoved {
        plugin: PluginId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file: Option<String>,
    },
    PluginGuide(PluginGuideView),
    PluginTest(PluginTestView),
    Ok,
}

/// Something that happened while a request runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// The job that does the work: a new one, or the same work already
    /// waiting.
    Queued {
        job: JobId,
        already_waiting: bool,
    },
    /// The job the request is following started.
    Started {
        job: JobId,
    },
    Progress {
        job: JobId,
        progress: ProgressView,
    },
}

/// One line from the daemon.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    Event(Event),
    Done(Box<Response>),
    Error(Failure),
}

pub use views::ListedSnapshot;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_round_trip_as_json() {
        let request = Envelope {
            protocol: PROTOCOL,
            request: Request::Enqueue {
                job: JobKind::Run {
                    plan: PlanId::new("usb-daily").unwrap(),
                },
                priority: None,
                wait: true,
            },
        };
        let line = serde_json::to_string(&request).unwrap();
        assert_eq!(
            line,
            r#"{"protocol":1,"request":{"request":"enqueue","job":{"kind":"run","plan":"usb-daily"},"wait":true}}"#
        );
        assert_eq!(serde_json::from_str::<Envelope>(&line).unwrap(), request);
    }

    #[test]
    fn names_match_the_wire_format() {
        let request = Request::DestRemove {
            destination: DestinationId::new("usb").unwrap(),
        };
        let json = serde_json::to_value(&request).unwrap();
        assert_eq!(json["request"], request.name());
        assert!(Request::NAMES.contains(&request.name()));
        assert_eq!(Request::Status { device: None }.name(), "status");
    }

    #[test]
    fn replies_round_trip_as_json() {
        let reply = Reply::Error(Failure {
            message: "can't open destination `usb`".into(),
            causes: vec!["it isn't plugged in".into()],
        });
        let line = serde_json::to_string(&reply).unwrap();
        assert_eq!(serde_json::from_str::<Reply>(&line).unwrap(), reply);
        let ok = serde_json::to_string(&Reply::Done(Box::new(Response::Ok))).unwrap();
        assert_eq!(ok, r#"{"done":{"response":"ok"}}"#);
    }
}
