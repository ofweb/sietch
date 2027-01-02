// Generated from `sietch-proto` by `cargo test -p sietch-web`; don't edit.
// `SIETCH_UPDATE_GENERATED=1 cargo test -p sietch-web` writes it again.

/* eslint-disable */

export type Action = "include" | "exclude";

export type Blocked = { "reason": "paused" } | { "reason": "limit" } | { "reason": "destination_busy", destination: DestinationId, } | { "reason": "unmet", unmet: Unmet, } | { "reason": "behind" };

export type ByteSize = number;

export type Capabilities = {
/**
 * Outbound HTTP/HTTPS hosts (`api.backblazeb2.com`, `*.backblazeb2.com`).
 */
http?: Array<CapabilityRequest>,
/**
 * External binaries the plugin may run (opaque to the WASM sandbox).
 */
command?: Array<CapabilityRequest>,
/**
 * Secret reference prefixes/schemes the plugin may ask the host to resolve.
 */
secrets?: Array<CapabilityRequest>,
/**
 * Filesystem folders the plugin may read/write through the host.
 */
files?: Array<CapabilityRequest>,
/**
 * Whether the plugin may initiate interactive browser/CLI OAuth sign-in.
 */
sign_in?: string | null, };

export type CapabilityRequest = {
/**
 * Allowed host pattern (`*.backblazeb2.com`, `127.0.0.1`), binary name
 * (`op`, `bw`), secret prefix (`op://`, `keychain://1password-*`), or
 * folder path.
 */
target: string,
/**
 * Human-readable reason shown on the consent screen.
 */
reason: string, };

export type CatalogEntry = { plan: PlanId,
/**
 * Where the run that backed this version up went.
 */
destination: DestinationId, path: string, kind: FileKind, size: ByteSize, mtime?: UnixTime | null,
/**
 * The run this version was first backed up in, and when it started.
 */
since_run: number, since: UnixTime, };

export type Change = { "change": "status" } | { "change": "queue" } | { "change": "devices" } | { "change": "destinations" } | { "change": "config" } | { "change": "progress", job: JobId, progress: ProgressView, } | { "change": "lagged" };

export type CheckSummary = { destination: DestinationId, snapshots: number,
/**
 * Every pack was read back, not only the index and the snapshots'
 * structure.
 */
read_data?: boolean,
/**
 * Things that are odd but don't harm what's stored, such as data no
 * snapshot uses that cleanup hasn't marked yet.
 */
warnings?: Array<string>,
/**
 * Explicit add-only protection status reported by the storage plugin
 * (e.g. Backblaze B2 key without `deleteFiles`).
 */
add_only?: boolean | null, };

export type Checked = {
/**
 * Empty when the config doesn't load.
 */
rules: Array<RuleRow>, plans: Array<PlanId>, tests: Array<TestRow>,
/**
 * Why the config doesn't load; empty when it does.
 */
problems: Array<Problem>, };

export type Comparison = { device: DeviceId, path: string, from: RunView, to: RunView,
/**
 * Sorted by path.
 */
differences: Array<FileDifference>, };

export type Conditions = { ac_power: boolean | null, metered: boolean | null, };

export type ConfigChange = {
/**
 * Counts up; `sietch config revert <id>` goes back to before it.
 */
id: number, at: UnixTime, summary: string,
/**
 * The files it changed.
 */
files: Array<string>, };

export type ConfigFileView = {
/**
 * Relative to the config folder: `sietch.toml`, `conf.d/work.toml`.
 */
path: string, text: string,
/**
 * When another device's file was published.
 */
edited_at?: UnixTime | null, };

export type ConfigHealth = { "status": "unconfigured", path: string, } | { "status": "valid", path: string, destinations: number, plans: number, } | { "status": "invalid", path: string, problem: Failure, };

export type ConfigText = {
/**
 * Relative to the config folder: `sietch.toml`, `conf.d/work.toml`.
 */
path: string, text: string, };

export type ConfigView = { device: DeviceId,
/**
 * What `~` stands for in them, here.
 */
home: string,
/**
 * `sietch.toml` first, then `conf.d/` by name.
 */
files: Array<ConfigFileView>, };

export type CredsHealth = { backend: string, status: CredsStatus, detail: string, stderr?: string | null, };

export type CredsStatus = "tpm2_and_host" | "host_key_only" | "unavailable";

export type DaemonHealth = { "status": "reachable", socket: string, uptime_secs: number, pid: number, } | { "status": "unreachable", socket: string, problem: string, };

export type DebugEntry = { action: string, program: string, args?: Array<string>, env?: Array<RedactedEnv>, exit_code?: number | null, duration_ms: number, stderr?: string, detail?: string | null, };

export type DestinationId = string;

export type DestinationSync = { destination: DestinationId,
/**
 * This device's records written to it.
 */
published: number,
/**
 * Each device whose records it holds.
 */
devices?: Array<DeviceSync>,
/**
 * Why it couldn't be read or written; the other destinations still
 * were.
 */
problem?: Failure | null, };

export type DestinationView = { name: DestinationId, plugin: string,
/**
 * The plugin's settings, as written in the config.
 */
settings: { [key in string]?: JsonValue }, location: string,
/**
 * `ready`, `empty` or `unreachable`.
 */
state: string, problem?: string | null,
/**
 * Explicit add-only protection status reported by the storage plugin
 * (e.g. Backblaze B2 key without `deleteFiles`).
 */
add_only?: boolean | null,
/**
 * Non-blocking warning from the storage plugin (e.g. B2 key includes
 * `deleteFiles`).
 */
add_only_warning?: string | null, };

export type DeviceId = string;

export type DeviceSync = { device: DeviceId,
/**
 * The last record applied, after the sync.
 */
position?: number | null,
/**
 * Records applied in this sync.
 */
applied: number,
/**
 * Why the next record wasn't applied: the device's records stop
 * there until it is resolved.
 */
problem?: string | null,
/**
 * Why the device's records (or the latest of them) don't count: it
 * isn't a member of the setup, or it was removed. Not a problem to
 * fix on this device.
 */
ignored?: string | null, };

export type DeviceView = { device: DeviceId,
/**
 * The device whose word it is trusted on: this one for a device it
 * paired with itself.
 */
via?: DeviceId | null,
/**
 * The device answering.
 */
this?: boolean,
/**
 * When its latest record was written.
 */
seen_at?: UnixTime | null, sietch_version?: string | null, removed_at?: UnixTime | null,
/**
 * The devices that removed it.
 */
removed_by?: Array<DeviceId>,
/**
 * It hasn't been heard from for a while: it may be off, or broken.
 */
stale?: boolean, plans: number,
/**
 * Plans whose latest run failed.
 */
failing: number,
/**
 * Plans that haven't succeeded for a while after they were due.
 */
stale_plans: number, };

export type DevicesView = { now: UnixTime, devices: Array<DeviceView>,
/**
 * Invites this device made that weren't used yet.
 */
invited?: Array<DeviceId>, };

export type Difference = "added" | "removed" | "changed";

export type DoctorView = { checked_at: UnixTime, binary_path: string, version: string, daemon: DaemonHealth, systemd: SystemdHealth, config: ConfigHealth, credentials: CredsHealth, tools: Array<ToolCheck>,
/**
 * Copyable, redacted Markdown rendering of this report.
 */
markdown: string, };

export type DumpFormat = "auto" | "raw" | "zip" | "tar";

export type DumpSummary = { snapshot: string, to: string, format: DumpFormat, files: number,
/**
 * The files' size, before any archive around them.
 */
size: ByteSize, };

export type EngineAnswer = { "answer": "checked" } & Checked | { "answer": "edited", text: string, } | { "answer": "validated", problems: Array<string>, } | { "answer": "failed", message: string, };

export type EngineCall = { "call": "check", files: Array<ConfigText>, home: string, } | { "call": "edit", text: string, edit: RuleEdit, } | { "call": "validate", rule: RuleSpec, plans: Array<PlanId>, home: string, };

export type EntryKind = "file" | "dir" | "symlink";

export type Envelope = { protocol: number, request: Request, };

export type Event = { "event": "queued", job: JobId, already_waiting: boolean, } | { "event": "started", job: JobId, } | { "event": "progress", job: JobId, progress: ProgressView, };

export type ExplainView = {
/**
 * Whether the path is there; one that isn't is explained as a file.
 */
exists: boolean, path: string, kind: EntryKind | null, matches: Array<RuleMatch>, verdict: Verdict, decided_by: RuleRef | null, plans: Array<PlanRoute>, };

export type Explanation = { path: string, kind: EntryKind | null, matches: Array<RuleMatch>, verdict: Verdict, decided_by: RuleRef | null, plans: Array<PlanRoute>, };

export type Failure = { message: string, causes?: Array<string>, };

export type FieldSpec = { key: string, label: string, required: boolean,
/**
 * True when this field holds a secret reference (`op://`, `keychain://`).
 */
secret: boolean, placeholder?: string | null, hint?: string | null, default_value?: string | null, };

export type FileDifference = { path: string, difference: Difference, before?: FileVersion | null, after?: FileVersion | null, };

export type FileKind = "file" | "dir" | "symlink" | "other";

export type FileVersion = { plan: PlanId, path: string, kind: FileKind, size: ByteSize, mtime?: UnixTime | null,
/**
 * A hash of the content's chunks: equal for equal content.
 */
content?: string | null, since_run: number, since: UnixTime,
/**
 * The snapshot of the run it was first backed up in, and where it is.
 */
snapshot: string, destination: DestinationId,
/**
 * The run that no longer had it, unchanged; `None` while it's current.
 */
until_run?: number | null, until?: UnixTime | null, };

export type HeldRun = {
/**
 * Released: cleanup goes by the plan's retention again.
 */
released_at?: UnixTime | null, changed: number, removed: number,
/**
 * The files the plan had before the run.
 */
before: number, };

export type Hold = { changed: number, removed: number,
/**
 * The files the plan had before the run.
 */
before: number, };

export type InTheWay = { path: string, why: InTheWayReason, };

export type InTheWayReason = "not_ours" | "changed";

export type InboxItem = { "kind": "config_problem", device: DeviceId, problem: Failure, } | { "kind": "plan_failed", device: DeviceId, plan: PlanId,
/**
 * When the first of these failures was.
 */
since: UnixTime, failures: number, last_success?: UnixTime | null, error?: Failure | null, } | { "kind": "run_held", device: DeviceId, plan: PlanId, run: number, started_at: UnixTime, changed: number, removed: number,
/**
 * The files the plan had before the run.
 */
before: number, } | { "kind": "check_failed", device: DeviceId, destination: DestinationId, at: UnixTime, error?: Failure | null, } | { "kind": "plan_stale", device: DeviceId, plan: PlanId, last_success?: UnixTime | null, } | { "kind": "receive_failed", receive: string, from: DeviceId, at?: UnixTime | null, error: Failure, } | { "kind": "receive_in_the_way", receive: string, from: DeviceId, in_the_way?: Array<InTheWay>, failed?: Array<Unreadable>, } | { "kind": "device_stale", device: DeviceId, seen_at?: UnixTime | null, };

export type InboxView = { now: UnixTime,
/**
 * The device answering: only it can release its held runs.
 */
device: DeviceId,
/**
 * The most pressing first: broken config, failing plans, then stale
 * ones.
 */
items: Array<InboxItem>, };

export type InviteDestinationView = { name: DestinationId, plugin: PluginId, needs_sign_in: boolean, };

export type InviteSecretCheck = { destination: DestinationId, field: string, reference: SecretRef, scheme: string, provider_configured: boolean, resolvable: boolean, resolved_bytes?: number | null, error?: string | null, };

export type JobId = number;

export type JobKind = { "kind": "run", plan: PlanId, } | { "kind": "cleanup", plan: PlanId, dry_run: boolean, } | { "kind": "restore", snapshot: string,
/**
 * Whose snapshot: another device's, read with the key it sealed
 * for this one. This device's if not given.
 */
device?: DeviceId | null, plan?: PlanId | null, destination?: DestinationId | null, paths?: Array<string>, to: string,
/**
 * Write into a folder that isn't empty, over the files there: `/`
 * with this restores in place.
 */
overwrite?: boolean,
/**
 * Each path goes straight into `to` under its own name, not at its
 * full path below it: a copy of a file or folder.
 */
flat?: boolean, } | { "kind": "receive", receive: string,
/**
 * The destination it reads from first: where the other device's
 * newest run is.
 */
destination?: DestinationId | null, } | { "kind": "check", destination: DestinationId,
/**
 * Read every pack back, not only the index and the snapshots'
 * structure.
 */
read_data?: boolean, };

export type JobPriority = "urgent" | "normal" | "background";

export type JobResult = { "result": "run" } & RunSummary | { "result": "cleanup" } & PlanCleanup | { "result": "restore" } & RestoreSummary | { "result": "receive" } & ReceiveSummary | { "result": "check" } & CheckSummary;

export type JobState = "waiting" | "running" | "succeeded" | "incomplete" | "failed" | "cancelled";

export type JobView = { id: JobId, priority: JobPriority, queued_as: JobPriority, state: JobState,
/**
 * Waiting: its position within its priority, from 1.
 */
position?: number | null,
/**
 * Waiting: why it hasn't started.
 */
blocked?: Blocked | null,
/**
 * It was running when the daemon stopped, and starts again.
 */
interrupted?: boolean,
/**
 * Running: someone cancelled it, and it's stopping.
 */
cancelling?: boolean, created_at: UnixTime, started_at?: UnixTime | null, finished_at?: UnixTime | null, progress?: ProgressView | null, result?: JobResult | null, error?: Failure | null, } & ({ "kind": "run", plan: PlanId, } | { "kind": "cleanup", plan: PlanId, dry_run: boolean, } | { "kind": "restore", snapshot: string,
/**
 * Whose snapshot: another device's, read with the key it sealed
 * for this one. This device's if not given.
 */
device?: DeviceId | null, plan?: PlanId | null, destination?: DestinationId | null, paths?: Array<string>, to: string,
/**
 * Write into a folder that isn't empty, over the files there: `/`
 * with this restores in place.
 */
overwrite?: boolean,
/**
 * Each path goes straight into `to` under its own name, not at its
 * full path below it: a copy of a file or folder.
 */
flat?: boolean, } | { "kind": "receive", receive: string,
/**
 * The destination it reads from first: where the other device's
 * newest run is.
 */
destination?: DestinationId | null, } | { "kind": "check", destination: DestinationId,
/**
 * Read every pack back, not only the index and the snapshots'
 * structure.
 */
read_data?: boolean, });

export type JoinInspectView = { device: DeviceId, from: DeviceId, destinations: Array<InviteDestinationView>,
/**
 * Secret schemes referenced by the invite that don't have a configured
 * provider on this computer yet (e.g. `"op"`).
 */
missing_providers: Array<string>, checks: Array<InviteSecretCheck>, };

export type JsonValue = number | string | boolean | Array<JsonValue> | { [key in string]?: JsonValue } | null;

export type ListedSnapshot = { destination: DestinationId, id: string, time: UnixTime, host: string,
/**
 * The plan it was made for, from its `sietch:plan=` tag. Snapshots
 * made by plain restic have none.
 */
plan: PlanId | null, paths: Array<string>, files: number, size: ByteSize,
/**
 * What the destination grew by when it was made.
 */
added: ByteSize, };

export type LocalEntry = { original: [DeviceId, string] | null, explanation: Explanation, state: LocalState, locations: Array<LocationStatus>, saved: Array<CatalogEntry>, };

export type LocalFiles = { folder: string, scanned: UnixTime, warnings: Array<string>, total: number, entries: Array<LocalEntry>, more: boolean, };

export type LocalState = "verified" | "disconnected" | "deleted" | "no_rule" | "excluded" | "outside_roots" | "received" | "unreadable" | "folder" | "new" | "changed" | "no_change_detected" | "unknown" | "partial";

export type LocationStatus = { retention: string, plan: PlanId, destination: DestinationId, state: LocalState, };

export type MatcherSpec = string | { all: Array<MatcherSpec>, } | { any: Array<MatcherSpec>, } | { not: MatcherSpec, };

export type Move = "up" | "down" | "next" | "end";

export type Next = { "kind": "manual" } | { "kind": "now" } | { "kind": "at", "at": UnixTime };

export type NodeView = { name: string, path: string, kind: EntryKind, state: State,
/**
 * The rule that decided everything here, when one rule did.
 */
rule: RuleRef | null,
/**
 * The plans everything here goes to, when that is the same throughout.
 */
plans: Array<PlanId> | null, included: Totals, left_out: Totals, not_walked?: boolean, collapsed?: boolean, error: string | null, children?: Array<NodeView>, };

export type PasswordChange = { "mode": "keep" } | { "mode": "set", "reference": SecretRef } | { "mode": "clear" };

export type PendingSecretAction = { "action": "generate", label: string, } | { "action": "stage", label: string, value: WireSecret, } | { "action": "save", secret_id: string, name: string, } | { "action": "reveal", secret_id: string, } | { "action": "verify", secret_id: string, reference: SecretRef, };

export type PendingSecretResult = { "outcome": "staged", secret_id: string, bytes: number, } | { "outcome": "saved", reference: SecretRef, bytes: number, logs: Array<DebugEntry>, markdown: string, } | { "outcome": "revealed", secret_id: string, value: WireSecret, bytes: number, } | { "outcome": "verified", matched: boolean, reference: SecretRef, resolved_bytes?: number | null, expected_bytes: number, error?: string | null, logs: Array<DebugEntry>, markdown: string, };

export type PlanCleanup = { plan: PlanId, destination: DestinationId, retention: Retention, kept: Array<SnapshotInfo>, removed: Array<SnapshotInfo>,
/**
 * Snapshots the retention doesn't keep, kept because they're from
 * before a held run that isn't released yet.
 */
held?: Array<SnapshotInfo>,
/**
 * Data no snapshot uses any more, marked now and deleted by a cleanup
 * a day or more later: a backup running meanwhile may still be about
 * to use it.
 */
marked: ByteSize,
/**
 * Data marked by an earlier cleanup and deleted now.
 */
deleted: ByteSize,
/**
 * Nothing was changed: this is what a cleanup would do.
 */
dry_run: boolean, };

export type PlanId = string;

export type PlanRoute = { plan: PlanId, by: RuleRef, };

export type PlanTotals = { plan: PlanId, files: number, bytes: ByteSize, };

export type PlanView = { disconnected?: boolean, plan: PlanId, destination: DestinationId, schedule: string, last_attempt?: UnixTime | null, last_success?: UnixTime | null,
/**
 * Failed runs since the last success.
 */
failures: number, next: Next,
/**
 * Its waiting or running job.
 */
job?: JobView | null,
/**
 * Why its last run failed, if it did.
 */
last_error?: Failure | null,
/**
 * It has gone a day past due without a success.
 */
stale?: boolean, };

export type PluginGuideView = { plugin: PluginId, name: string, markdown: string, };

export type PluginId = string;

export type PluginKind = "storage" | "secret-provider" | "notifier";

export type PluginMutationView = { plugin: PluginView, file?: string | null,
/**
 * Newly requested capabilities discovered during an update (when non-empty,
 * the plugin is blocked until re-enabled with `approve_grants: true`).
 */
expanded: Array<string>, };

export type PluginPrereqView = { binary: string, reason: string, found: boolean, path?: string | null, version?: string | null, };

export type PluginTestView = { plugin: PluginId, ok: boolean, summary: string, add_only?: boolean | null, warning?: string | null, vaults: Array<string>, capability_denied?: string | null, logs: Array<DebugEntry>, markdown: string, };

export type PluginView = { id: PluginId, name: string, version: string, kind: PluginKind, summary: string, shipped: boolean, enabled: boolean,
/**
 * True when `[plugin.<id>]` is explicitly recorded in config.
 */
explicitly_configured: boolean,
/**
 * True when the plugin cannot run until the user explicitly approves its
 * requested capabilities (new third-party install or expanded update).
 */
needs_consent: boolean,
/**
 * Capabilities newly added by an update that are awaiting explicit approval.
 */
pending_expanded: Array<string>, source?: string | null,
/**
 * Secret URI scheme handled when `kind == SecretProvider`.
 */
scheme?: string | null, prerequisites: Array<PluginPrereqView>, fields: Array<FieldSpec>, requested: Capabilities, granted: Capabilities, };

export type PluginsView = { plugins: Array<PluginView>, };

export type PreviewView = { roots: Array<NodeView>, included: Totals, left_out: Totals, plans: Array<PlanTotals>, errors: number, };

export type Problem = { at?: WrittenAt | null, message: string, };

export type ProgressView = { files_read: number, bytes_read: ByteSize,
/**
 * The path being read.
 */
current: string, };

export type QueueView = { paused: boolean, running: Array<JobView>,
/**
 * In the order they'll start.
 */
waiting: Array<JobView>,
/**
 * Newest first.
 */
finished: Array<JobView>, };

export type ReceiveSummary = { receive: string, from: DeviceId,
/**
 * Copies restored: new ones and newer versions.
 */
fetched: number, fetched_bytes: ByteSize,
/**
 * Files already there as the wanted version, now kept as copies.
 */
adopted: number,
/**
 * Copies the rule no longer wants, deleted.
 */
removed: number, in_the_way?: Array<InTheWay>,
/**
 * Copies that couldn't be fetched or removed, and why.
 */
failed?: Array<Unreadable>,
/**
 * The other device's newest run this caught up with.
 */
seen_run?: number | null, };

export type ReceiveView = { name: string, from: DeviceId,
/**
 * The folder on the other device it starts from.
 */
folder: string,
/**
 * Where the copies go here.
 */
into: string,
/**
 * The matcher as written.
 */
matcher: string, enabled: boolean, copies: number, bytes: ByteSize,
/**
 * When it last finished, and how.
 */
last_at?: UnixTime | null, last?: ReceiveSummary | null, error?: Failure | null, };

export type ReceivesView = { now: UnixTime, receives: Array<ReceiveView>, };

export type RecoveryItem = { label: string, provider: string, source: RecoverySource, tier: RecoveryTier, destination?: DestinationId | null, note: string, };

export type RecoverySource = { "kind": "device_key" } | { "kind": "reference", "reference": SecretRef };

export type RecoverySummaryView = { device: DeviceId, items: Array<RecoveryItem>, };

export type RecoveryTier = "off_machine" | "local_only" | "replaceable";

export type RedactedEnv = { name: string, redacted: string, };

export type Reply = { "event": Event } | { "done": Response } | { "error": Failure };

export type Request = { "request": "status", device?: DeviceId | null, } | { "request": "queue" } | { "request": "enqueue", job: JobKind,
/**
 * Instead of the job's own priority.
 */
priority?: JobPriority | null, wait: boolean, } | { "request": "wait", job: JobId, } | { "request": "move", job: JobId, to: Move, } | { "request": "prioritize", job: JobId, priority: JobPriority, } | { "request": "cancel", job: JobId, } | { "request": "retry", job: JobId, } | { "request": "pause" } | { "request": "resume" } | { "request": "dest_list" } | { "request": "dest_init", destination: DestinationId, new_chunker_params: boolean, } | { "request": "dest_add", destination: DestinationId, plugin: PluginId, settings: { [key in string]?: string },
/**
 * Without one, the device derives its own.
 */
password?: SecretRef | null, } | { "request": "dest_remove", destination: DestinationId, } | { "request": "snapshots", plan?: PlanId | null, destination?: DestinationId | null,
/**
 * Another device's snapshots, read with the key it sealed for this
 * one.
 */
device?: DeviceId | null, } | { "request": "dest_password", destination: DestinationId, device?: DeviceId | null, } | { "request": "sync" } | { "request": "ls",
/**
 * Absolute; `/` if not given.
 */
path?: string | null, plan?: PlanId | null,
/**
 * This device if not given.
 */
device?: DeviceId | null,
/**
 * What this run held, instead of each plan's latest.
 */
run?: number | null, } | { "request": "runs", plan?: PlanId | null,
/**
 * This device if not given.
 */
device?: DeviceId | null, } | { "request": "run_release", run: number, } | { "request": "compare", path: string, from: number, to: number,
/**
 * This device if not given.
 */
device?: DeviceId | null, } | { "request": "dump",
/**
 * An id, the start of one, or `latest`.
 */
snapshot: string, path: string,
/**
 * The file to write: absolute, or below the home folder with `~/`.
 */
to: string, format: DumpFormat,
/**
 * Another device's snapshot, read with the key it gave this one.
 */
device?: DeviceId | null,
/**
 * Where the snapshot is [default: the only destination].
 */
destination?: DestinationId | null, } | { "request": "history", path: string, plan?: PlanId | null, device?: DeviceId | null, } | { "request": "invite", device: DeviceId, } | { "request": "join",
/**
 * The invite's text, as `sietch invite` wrote it.
 */
invite: string,
/**
 * Where a destination is on this computer, when not where the
 * invite says.
 */
paths?: { [key in DestinationId]?: string },
/**
 * How this computer gets a destination's password, when not as
 * the invite says.
 */
passwords?: { [key in DestinationId]?: SecretRef }, } | { "request": "devices" } | { "request": "device_remove", device: DeviceId, } | { "request": "config_show", device?: DeviceId | null, } | { "request": "config_set",
/**
 * Each file's whole new text; files not named stay as they are.
 */
files: Array<ConfigText>,
/**
 * What the change does, for the history: `Edited rules`.
 */
summary?: string | null, } | { "request": "config_history" } | { "request": "config_revert", change: number, latest_only?: boolean | null, } | { "request": "protect", path: string, new_destination?: DestinationId | null, schedule?: string | null, plan: PlanId, revision?: string | null, } | { "request": "changes", filter?: LocalState | null, offset: number, } | { "request": "verify_file", path: string, plan: PlanId, } | { "request": "enroll_drive", mount: string, target: string, destination: boolean, split?: PlanId | null, revision?: string | null, } | { "request": "local_files", folder: string, offset: number, } | { "request": "preview", paths?: Array<string>, plan?: PlanId | null, files?: Array<ConfigText>, } | { "request": "explain", path: string, files?: Array<ConfigText>, } | { "request": "plan_add", plan: PlanId, destination: DestinationId,
/**
 * As in the config: `hourly`, `daily 03:00`, `manual`, ...
 */
schedule: string,
/**
 * Such as `~/Documents`.
 */
folders?: Array<string>, } | { "request": "receive_list" } | { "request": "receive_add", name: string, from: DeviceId,
/**
 * Starting from one folder of `from`'s, like
 * `glob:/home/anna/Pictures/**`.
 */
match: MatcherSpec,
/**
 * The folder here that takes the place of the one the match starts
 * from: absolute, or below `~/`.
 */
into: string, } | { "request": "receive_remove", name: string, keep?: boolean, } | { "request": "inbox" } | { "request": "ui_link" } | { "request": "doctor" } | { "request": "secrets_list" } | { "request": "secret_setup", name: string, kind: string, token?: WireSecret | null, token_ref?: SecretRef | null, vault?: string | null, writable: boolean, make_default: boolean, } | { "request": "secret_default", provider: string, } | { "request": "secret_store", name: string, value: WireSecret, } | { "request": "secret_health", provider?: string | null, } | { "request": "secret_test", reference: SecretRef, } | { "request": "secret_remove", name: string, credential: boolean, } | { "request": "dest_guide", plugin: PluginId, } | { "request": "dest_set", destination: DestinationId, settings: { [key in string]?: string }, password: PasswordChange, } | { "request": "dest_sign_in" } & SignInAction | { "request": "pending_secret" } & PendingSecretAction | { "request": "recovery_summary" } | { "request": "join_inspect", invite: string, } | { "request": "plugin_list" } | { "request": "plugin_install", source: string, dev: boolean, } | { "request": "plugin_enable", plugin: PluginId, approve_grants: boolean,
/**
 * Optional snapshot of the capabilities reviewed in the UI; if the
 * plugin's manifest changed on disk since review, enable is refused.
 */
expected_grants?: Capabilities | null, } | { "request": "plugin_disable", plugin: PluginId, } | { "request": "plugin_update", plugin: PluginId, } | { "request": "plugin_remove", plugin: PluginId, } | { "request": "plugin_guide", plugin: PluginId, } | { "request": "plugin_test", plugin: PluginId, settings: { [key in string]?: string }, };

export type Response = { "response": "status" } & StatusView | { "response": "queue" } & QueueView | { "response": "queued", job: JobView, already_waiting: boolean, } | { "response": "finished", job: JobView, } | { "response": "destinations", destinations: Array<DestinationView>, } | { "response": "initialised", destination: DestinationId, location: string, version: number, chunker_polynomial: string,
/**
 * The destination whose chunker settings it reuses.
 */
chunker_params_from?: DestinationId | null, } | { "response": "config_changed", file: string, } | { "response": "snapshots", snapshots: Array<ListedSnapshot>,
/**
 * Destinations that couldn't be read; the others' snapshots are
 * still listed.
 */
problems?: Array<Failure>, } | { "response": "synced", destinations: Array<DestinationSync>, } | { "response": "listing", device: DeviceId, path: string, entries: Array<CatalogEntry>, } | { "response": "history", device: DeviceId, path: string, versions: Array<FileVersion>, } | { "response": "runs", device: DeviceId, runs: Array<RunView>, } | { "response": "released", run: RunView, } | { "response": "compared" } & Comparison | { "response": "dumped" } & DumpSummary | { "response": "invited", device: DeviceId, invite: string, } | { "response": "joined", device: DeviceId, inviter: DeviceId, file: string, } | { "response": "password", destination: DestinationId, device: DeviceId,
/**
 * Where the repository is, for `restic -r`.
 */
location: string, password: string, } | { "response": "devices" } & DevicesView | { "response": "config" } & ConfigView | { "response": "config_saved" } & ConfigChange | { "response": "config_history", changes: Array<ConfigChange>, } | { "response": "protection_preview", selected_paths: number, sample: Array<string>, revision: string, explanation: Explanation, folder: boolean, destination: DestinationId, schedule: string, retention: string, overrides_exclusion: boolean, } | { "response": "file_verified", equal: boolean, run: number, } | { "response": "drive_preview", mount: string, uuid: string, affected: number, revision: string, } | { "response": "local_files" } & LocalFiles | { "response": "preview" } & PreviewView | { "response": "explained" } & ExplainView | { "response": "inbox" } & InboxView | { "response": "receives" } & ReceivesView | { "response": "ui_link", url: string, } | { "response": "doctor" } & DoctorView | { "response": "secrets" } & SecretsView | { "response": "secret_setup_result", file: string, provider: string, token_ref?: SecretRef | null, logs?: Array<DebugEntry>, markdown: string, } | { "response": "secret_stored", reference: SecretRef, bytes: number, logs?: Array<DebugEntry>, markdown: string, } | { "response": "secret_health" } & SecretHealthView | { "response": "secret_test" } & SecretTestView | { "response": "secret_removed", name: string, credential: boolean, file?: string | null, } | { "response": "dest_guide", plugin: PluginId, markdown: string, } | { "response": "sign_in_status" } & SignInStatusView | { "response": "pending_secret" } & PendingSecretResult | { "response": "recovery_summary" } & RecoverySummaryView | { "response": "join_inspect" } & JoinInspectView | { "response": "plugins" } & PluginsView | { "response": "plugin_updated" } & PluginMutationView | { "response": "plugin_removed", plugin: PluginId, file?: string | null, } | { "response": "plugin_guide" } & PluginGuideView | { "response": "plugin_test" } & PluginTestView | { "response": "ok" };

export type RestoreSummary = { snapshot: string, files: number, dirs: number, size: ByteSize, };

export type Retention = { last?: number | null, hourly?: number | null, daily?: number | null, weekly?: number | null, monthly?: number | null, yearly?: number | null, };

export type RuleEdit = { "edit": "move", from: number, to: number, } | { "edit": "enable", index: number, enabled: boolean, } | { "edit": "replace", index: number, rule: RuleSpec, } | { "edit": "insert", index: number, rule: RuleSpec, } | { "edit": "remove", index: number, };

export type RuleMatch = { rule: RuleRef, action: Action | null,
/**
 * The folder the rule matched, when it matched an ancestor rather than
 * the path itself.
 */
via: string | null, };

export type RuleName = string;

export type RuleRef = { position: number, name?: RuleName | null, };

export type RuleRow = {
/**
 * 1-based, across every file; later rules win.
 */
position: number, at: WrittenAt,
/**
 * Its index among its file's `[[rule]]` entries, which edits name.
 */
index: number, spec: RuleSpec, };

export type RuleSpec = { name?: RuleName | null, match: MatcherSpec,
/**
 * A rule without an action only changes routing.
 */
action?: Action | null, to?: Array<PlanId> | null, to_add?: Array<PlanId>, to_remove?: Array<PlanId>,
/**
 * Apply this routing edit only to paths currently routed to this plan.
 */
if_routed_to?: PlanId | null, enabled: boolean, };

export type RunSummary = { plan: PlanId, destination: DestinationId,
/**
 * The run's number in the catalog: this device's runs count up from 1.
 */
run?: number | null,
/**
 * The run changed or lost a large share of the plan's files, so it's
 * held: cleanup keeps everything before it until it's released.
 */
held?: Hold | null,
/**
 * Paths the walk couldn't read, so the snapshot is without them.
 */
unreadable?: Array<Unreadable>, snapshot: string, parent: string | null, host: string, paths: Array<string>, files_new: number, files_changed: number, files_unmodified: number, dirs: number,
/**
 * Files opened and read: new and changed ones.
 */
files_read: number, bytes_read: ByteSize,
/**
 * What the destination grew by, before compression.
 */
data_added: ByteSize,
/**
 * Selected paths that disappeared before they were backed up.
 */
vanished: number,
/**
 * Paths that couldn't be read for another reason.
 */
errors: number, };

export type RunView = {
/**
 * The run's number: each device's runs count up from 1, across its
 * plans.
 */
run: number, plan: PlanId, destination: DestinationId, snapshot: string, started_at: UnixTime, finished_at: UnixTime,
/**
 * Some files couldn't be read, so the snapshot is without them.
 */
partial?: boolean, files: number, size: ByteSize, files_new: number, files_changed: number, files_removed: number,
/**
 * Held for changing or losing a large share of the plan's files.
 */
held?: HeldRun | null, };

export type SecretHealthView = { provider: string, summary: string, cli_path?: string | null, cli_version?: string | null, logs: Array<DebugEntry>, markdown: string, } & ({ "status": "connected", vaults: Array<VaultView>, } | { "status": "failed", error: string, });

export type SecretProviderView = { name: string, kind: string, scheme: string, token_ref?: SecretRef | null, has_token: boolean, vault?: string | null, writable: boolean, };

export type SecretRef = string;

export type SecretTestView = { reference: SecretRef, duration_ms: number, logs: Array<DebugEntry>, markdown: string, } & ({ "status": "resolved", bytes: number, } | { "status": "failed", error: string, });

export type SecretsView = {
/**
 * `"keychain"` or the name of a configured provider.
 */
default_provider: string, keychain: CredsHealth,
/**
 * Names of credentials sealed in `keychain://` (never their values).
 */
stored_credentials: Array<string>, providers: Array<SecretProviderView>,
/**
 * Live status of the `op` binary on the daemon's `PATH`.
 */
one_password_cli: ToolCheck,
/**
 * Embedded Markdown setup guide (`docs/1password.md`).
 */
one_password_guide: string, };

export type SignInAction = { "action": "start", destination?: DestinationId | null, client_id?: string | null, client_secret?: SecretRef | null, } | { "action": "poll", session_id: string, };

export type SignInStatusView = { "status": "started", session_id: string, auth_url: string, } | { "status": "waiting", session_id: string, auth_url: string, } | { "status": "ready", session_id: string,
/**
 * Ephemeral in-memory handle (expires after 10 minutes or on verify/save).
 */
secret_id: string, bytes: number, logs: Array<DebugEntry>, markdown: string, } | { "status": "failed", session_id: string, error: string, logs: Array<DebugEntry>, markdown: string, };

export type SnapshotInfo = { id: string, time: UnixTime, host: string,
/**
 * The plan it was made for, from its `sietch:plan=` tag. Snapshots
 * made by plain restic have none.
 */
plan: PlanId | null, paths: Array<string>, files: number, size: ByteSize,
/**
 * What the destination grew by when it was made.
 */
added: ByteSize, };

export type State = "in" | "out" | "partly" | "not_selected";

export type StatusView = { now: UnixTime,
/**
 * This device, as the catalog knows it.
 */
device: DeviceId,
/**
 * Jobs wait until the device has read its own records, so its next
 * ones follow on.
 */
reading_own_records?: boolean,
/**
 * Another device's status, from its records: when the latest was
 * written.
 */
other_device?: boolean, seen_at?: UnixTime | null,
/**
 * The other device hasn't been heard from for a while.
 */
stale?: boolean, paused: boolean, conditions: Conditions, plans: Array<PlanView>,
/**
 * The config can't be read: the daemon keeps using the last one that
 * could, if any.
 */
config_problem?: Failure | null, };

export type SystemdHealth = {
/**
 * Whether `systemctl --user` is available on this host.
 */
available: boolean, service_state: UnitState, socket_state: UnitState, unit_exec_start?: string | null, exec_start_matches?: boolean | null, desktop_installed: boolean, icon_installed: boolean, desktop_exec?: string | null, desktop_matches?: boolean | null, linger?: boolean | null, linger_note: string, error?: string | null, };

export type TestRow = {
/**
 * `test #2 `name``.
 */
label: string, at: WrittenAt, path: string, passed: boolean,
/**
 * What didn't match, for a failed test.
 */
problems?: Array<string>, };

export type ToolCheck = { name: string, required: boolean, found: boolean, path?: string | null, version?: string | null, note?: string | null, };

export type Totals = { files: number, bytes: ByteSize, };

export type UnitState = { "state": "active" } | { "state": "listening" } | { "state": "inactive" } | { "state": "failed" } | { "state": "not-installed" } | { "state": "unavailable" } | { "state": "other", "detail": string };

export type UnixTime = number;

export type Unmet = "disconnected" | { "ac_power": { wanted: boolean, } } | { "metered": { wanted: boolean, } };

export type Unreadable = { path: string, error: string, };

export type VaultView = { id: string, name: string, };

export type Verdict = "included" | "excluded" | "not_selected";

export type WireSecret = string;

export type WrittenAt = { file: string, line: number, };
