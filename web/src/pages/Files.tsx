// Every device's files as any run had them: browse, see a file's versions,
// compare two runs of a folder, download, restore onto this computer, and
// copy another device's files here, once or kept up to date.

import { useEffect, useMemo, useState } from "react";

import { LocalFiles } from "./LocalFiles";
import type {
  CatalogEntry,
  DeviceId,
  DestinationId,
  Difference,
  FileVersion,
  RunView,
} from "../api.generated";
import {
  Button,
  Chip,
  Dialog,
  Empty,
  ErrorNotice,
  Field,
  Icon,
  Menu,
  Notice,
  PageHead,
  Skeleton,
  type Tone,
} from "../components/ui";
import { absolute, bytes, relative } from "../format";
import {
  useAct,
  useComparison,
  useConfig,
  useDevices,
  useHistory,
  useListing,
  useRuns,
  useStatus,
} from "../queries";
import { Link } from "../router";

/** The daemon's time: in tests it isn't the browser's. */
function useNow(): number {
  const status = useStatus(null);
  return status.data?.now ?? Math.floor(Date.now() / 1000);
}

/** The last part of a path; `/` for the root. */
function nameOf(path: string): string {
  return path === "/" ? "/" : (path.split("/").pop() ?? path);
}

/** `path` as seen from inside `folder`. */
function below(folder: string, path: string): string {
  const prefix = folder === "/" ? "/" : `${folder}/`;
  return path.startsWith(prefix) ? path.slice(prefix.length) : path;
}

/** What a download or restore reads: a snapshot of a device, and where. */
type Source = {
  device: DeviceId;
  snapshot: string;
  destination: DestinationId;
  /** For people: which run, and when. */
  label: string;
};

function sourceOf(device: DeviceId, run: RunView): Source {
  return {
    device,
    snapshot: run.snapshot,
    destination: run.destination,
    label: `run ${run.run}, ${absolute(run.started_at)}`,
  };
}

function versionSource(device: DeviceId, version: FileVersion): Source {
  return {
    device,
    snapshot: version.snapshot,
    destination: version.destination,
    label: `run ${version.since_run}, ${absolute(version.since)}`,
  };
}

function downloadUrl(source: Source, path: string): string {
  const query = new URLSearchParams({
    snapshot: source.snapshot,
    path,
    device: source.device,
    destination: source.destination,
  });
  return `/api/download?${query.toString()}`;
}

/** A folder for a restore that is new each minute. */
function newFolder(device: DeviceId): string {
  const d = new Date();
  const pad = (n: number) => String(n).padStart(2, "0");
  const stamp = `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(
    d.getHours(),
  )}${pad(d.getMinutes())}`;
  return `~/Restored/${device} ${stamp}`;
}

/** The modal frame the history, restore and compare views share. */
function RestoreDialog({
  target,
  onClose,
  onQueued,
}: {
  target: { path: string; source: Source; folder: boolean } | null;
  onClose: () => void;
  onQueued: (path: string) => void;
}) {
  const act = useAct();
  const [mode, setMode] = useState<"new" | "in_place">("new");
  const [to, setTo] = useState("");
  useEffect(() => {
    if (target) {
      setMode("new");
      setTo(newFolder(target.source.device));
      act.reset();
    }
    // Only when another path is picked.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [target]);
  if (!target) return <Dialog open={false} title="Restore" onClose={onClose} children={null} />;
  const { path, source, folder } = target;
  const submit = () =>
    act.mutate(
      {
        request: "enqueue",
        job: {
          kind: "restore",
          snapshot: source.snapshot,
          device: source.device,
          destination: source.destination,
          paths: [path],
          to: mode === "in_place" ? "/" : to.trim(),
          overwrite: mode === "in_place",
        },
        priority: null,
        wait: false,
      },
      {
        onSuccess: () => {
          onQueued(path);
          onClose();
        },
      },
    );
  return (
    <Dialog
      open
      title={`Restore ${nameOf(path)}`}
      onClose={onClose}
      actions={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button
            kind={mode === "in_place" ? "danger-solid" : "primary"}
            busy={act.isPending}
            disabled={mode === "new" && !to.trim()}
            onClick={submit}
          >
            {mode === "in_place" ? "Restore over it" : "Restore"}
          </Button>
        </>
      }
    >
      <p style={{ margin: 0 }}>
        <span className="mono" style={{ overflowWrap: "anywhere" }}>
          {path}
        </span>
        <br />
        <span className="small muted">
          From {source.device}&rsquo;s {source.label}
        </span>
      </p>
      <fieldset className="field">
        <legend>Where to</legend>
        <div className="choices" style={{ marginTop: 6 }}>
          <label className="choice">
            <input
              type="radio"
              name="restore-to"
              checked={mode === "new"}
              onChange={() => setMode("new")}
            />
            <span>
              <strong>Into a new folder</strong>
              <br />
              <span className="small muted">Nothing on this computer is replaced.</span>
            </span>
          </label>
          <label className="choice">
            <input
              type="radio"
              name="restore-to"
              checked={mode === "in_place"}
              onChange={() => setMode("in_place")}
            />
            <span>
              <strong>Where it was</strong>
              <br />
              <span className="small muted">Over what&rsquo;s there on this computer now.</span>
            </span>
          </label>
        </div>
      </fieldset>
      {mode === "new" ? (
        <Field
          label="Restore into"
          hint={`${folder ? "The folder" : "The file"} goes inside it at its full original path. It must be new or empty.`}
        >
          {(id) => (
            <input id={id} value={to} onChange={(e) => setTo(e.target.value)} spellCheck={false} />
          )}
        </Field>
      ) : (
        <Notice tone="warn" title="This replaces what's there now">
          {folder
            ? `Files in ${path} on this computer that differ from this version are overwritten. Files that aren't in it are left alone.`
            : `${path} on this computer is overwritten with this version.`}
        </Notice>
      )}
      {act.error && <ErrorNotice error={act.error} />}
    </Dialog>
  );
}

/** What a glob reads as more than itself: such a folder is received by a
 * rule written in the config instead. */
const GLOB = /[*?[\]{}\\]/;

/** Copies another device's file or folder here: once, under its own name
 * in a folder; or, for a folder, kept up to date as a receive. */
function CopyDialog({
  target,
  onClose,
  onDone,
}: {
  target: { path: string; source: Source; folder: boolean } | null;
  onClose: () => void;
  onDone: (done: { path: string; kept: boolean }) => void;
}) {
  const act = useAct();
  const [mode, setMode] = useState<"once" | "kept">("once");
  const [to, setTo] = useState("");
  const [into, setInto] = useState("");
  const [name, setName] = useState("");
  useEffect(() => {
    if (target) {
      const folderName = nameOf(target.path);
      setMode("once");
      setTo("~/Downloads");
      setInto(`~/${folderName} from ${target.source.device}`);
      setName(folderName.toLowerCase().replace(/[^a-z0-9_-]+/g, "-"));
      act.reset();
    }
    // Only when another path is picked.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [target]);
  if (!target) return <Dialog open={false} title="Copy" onClose={onClose} children={null} />;
  const { path, source, folder } = target;
  const canKeep = folder && !GLOB.test(path);
  const submit = () => {
    const done = {
      onSuccess: () => {
        onDone({ path, kept: mode === "kept" });
        onClose();
      },
    };
    if (mode === "kept") {
      act.mutate(
        {
          request: "receive_add",
          name: name.trim(),
          from: source.device,
          match: `glob:${path}/**`,
          into: into.trim(),
        },
        done,
      );
    } else {
      act.mutate(
        {
          request: "enqueue",
          job: {
            kind: "restore",
            snapshot: source.snapshot,
            device: source.device,
            destination: source.destination,
            paths: [path],
            to: to.trim(),
            flat: true,
          },
          priority: null,
          wait: false,
        },
        done,
      );
    }
  };
  const ready = mode === "once" ? to.trim() !== "" : into.trim() !== "" && name.trim() !== "";
  return (
    <Dialog
      open
      title={`Copy ${nameOf(path)} to this computer`}
      onClose={onClose}
      actions={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button kind="primary" busy={act.isPending} disabled={!ready} onClick={submit}>
            {mode === "kept" ? "Keep it up to date" : "Copy"}
          </Button>
        </>
      }
    >
      <p style={{ margin: 0 }}>
        <span className="mono" style={{ overflowWrap: "anywhere" }}>
          {path}
        </span>
        <br />
        <span className="small muted">
          From {source.device}&rsquo;s backups, so it works while {source.device} is off.
        </span>
      </p>
      <fieldset className="field">
        <legend>How</legend>
        <div className="choices" style={{ marginTop: 6 }}>
          <label className="choice">
            <input
              type="radio"
              name="copy-how"
              checked={mode === "once"}
              onChange={() => setMode("once")}
            />
            <span>
              <strong>Once</strong>
              <br />
              <span className="small muted">As it is in {source.label}.</span>
            </span>
          </label>
          <label className="choice" aria-disabled={!canKeep}>
            <input
              type="radio"
              name="copy-how"
              checked={mode === "kept"}
              disabled={!canKeep}
              onChange={() => setMode("kept")}
            />
            <span>
              <strong>Keep it up to date</strong>
              <br />
              <span className="small muted">
                {!folder
                  ? "Only a folder can be kept up to date."
                  : canKeep
                    ? `The copies follow each of ${source.device}'s backups, and are read-only here.`
                    : "Its name has a character globs use: write its receive in the config instead."}
              </span>
            </span>
          </label>
        </div>
      </fieldset>
      {mode === "once" ? (
        <Field
          label="Copy into"
          hint={`The ${folder ? "folder" : "file"} goes inside it as ${nameOf(path)}; nothing there is replaced.`}
        >
          {(id) => (
            <input id={id} value={to} onChange={(e) => setTo(e.target.value)} spellCheck={false} />
          )}
        </Field>
      ) : (
        <>
          <Field label="Keep the copies in" hint="A folder of their own: its other files are left alone.">
            {(id) => (
              <input
                id={id}
                value={into}
                onChange={(e) => setInto(e.target.value)}
                spellCheck={false}
              />
            )}
          </Field>
          <Field label="Call it" hint="How Devices and the inbox name it.">
            {(id) => (
              <input
                id={id}
                value={name}
                onChange={(e) => setName(e.target.value)}
                spellCheck={false}
              />
            )}
          </Field>
        </>
      )}
      {act.error && <ErrorNotice error={act.error} />}
    </Dialog>
  );
}

function HistoryDialog({
  device,
  path,
  onClose,
  onRestore,
}: {
  device: DeviceId;
  path: string | null;
  onClose: () => void;
  onRestore: (path: string, source: Source) => void;
}) {
  const history = useHistory(device, path);
  const now = useNow();
  const versions = [...(history.data?.versions ?? [])].reverse();
  return (
    <Dialog open={path !== null} title={`Versions of ${nameOf(path ?? "/")}`} onClose={onClose} wide>
      <p className="mono small muted" style={{ overflowWrap: "anywhere", margin: 0 }}>
        {path}
      </p>
      {history.isPending && path !== null ? (
        <Skeleton lines={3} />
      ) : history.error ? (
        <ErrorNotice error={history.error} retry={() => void history.refetch()} />
      ) : (
        <ul className="list card" aria-label="Versions">
          {versions.map((version) => {
            const source = versionSource(device, version);
            return (
              <li key={`${version.plan}-${version.since_run}`}>
                <div className="item-main">
                  <div className="row">
                    <span className="item-title">
                      {relative(version.since, now)}
                    </span>
                    {version.until_run == null ? (
                      <Chip tone="ok">Current</Chip>
                    ) : (
                      <Chip>Until run {version.until_run}</Chip>
                    )}
                  </div>
                  <div className="item-sub">
                    Run {version.since_run} · {absolute(version.since)} ·{" "}
                    {version.kind === "dir" ? "folder" : bytes(version.size)}
                    {version.mtime != null && ` · modified ${absolute(version.mtime)}`}
                  </div>
                </div>
                <div className="row" style={{ gap: 6 }}>
                  {version.kind !== "dir" && (
                    <a className="btn" data-size="small" href={downloadUrl(source, path ?? "/")} download>
                      <Icon name="download" />
                      Download
                    </a>
                  )}
                  <Button size="small" onClick={() => onRestore(path ?? "/", source)}>
                    Restore…
                  </Button>
                </div>
              </li>
            );
          })}
        </ul>
      )}
    </Dialog>
  );
}

const differenceTone: Record<Difference, Tone> = {
  added: "ok",
  removed: "bad",
  changed: "info",
};

const differenceText: Record<Difference, string> = {
  added: "Added",
  removed: "Removed",
  changed: "Changed",
};

function CompareDialog({
  open,
  device,
  path,
  runs,
  initial,
  onClose,
}: {
  open: boolean;
  device: DeviceId;
  path: string;
  runs: RunView[];
  initial: RunView | null;
  onClose: () => void;
}) {
  const [to, setTo] = useState<number | null>(null);
  const [from, setFrom] = useState<number | null>(null);
  useEffect(() => {
    if (!open || !initial) return;
    const earlier = runs.find((r) => r.plan === initial.plan && r.run < initial.run);
    setTo(initial.run);
    setFrom(earlier?.run ?? null);
  }, [open, initial, runs]);
  const toRun = runs.find((r) => r.run === to);
  const sameplan = runs.filter((r) => r.plan === toRun?.plan);
  const chosen = open && from !== null && to !== null && from !== to ? { from, to } : null;
  const comparison = useComparison(device, path, chosen);
  const runLabel = (r: RunView) => `Run ${r.run} · ${absolute(r.started_at)}`;
  const differences = comparison.data?.differences ?? [];
  return (
    <Dialog open={open} title={`Compare ${nameOf(path)}`} onClose={onClose} wide>
      <div className="row" style={{ alignItems: "flex-end" }}>
        <Field label="From">
          {(id) => (
            <select
              id={id}
              value={from ?? ""}
              onChange={(e) => setFrom(e.target.value ? Number(e.target.value) : null)}
            >
              <option value="">Choose a run</option>
              {sameplan.map((r) => (
                <option key={r.run} value={r.run}>
                  {runLabel(r)}
                </option>
              ))}
            </select>
          )}
        </Field>
        <Field label="To">
          {(id) => (
            <select
              id={id}
              value={to ?? ""}
              onChange={(e) => setTo(Number(e.target.value))}
            >
              {runs.map((r) => (
                <option key={r.run} value={r.run}>
                  {runLabel(r)} · {r.plan}
                </option>
              ))}
            </select>
          )}
        </Field>
      </div>
      {!chosen ? (
        <p className="muted">
          {sameplan.length < 2
            ? `Plan ${toRun?.plan ?? ""} has run only once, so there's nothing to compare yet.`
            : "Choose two runs of the plan."}
        </p>
      ) : comparison.isPending ? (
        <Skeleton lines={3} />
      ) : comparison.error ? (
        <ErrorNotice error={comparison.error} retry={() => void comparison.refetch()} />
      ) : differences.length === 0 ? (
        <p className="muted">Nothing changed in this folder between these runs.</p>
      ) : (
        <>
          <p className="small muted">
            {(["added", "removed", "changed"] as const)
              .map((d) => `${differences.filter((x) => x.difference === d).length} ${d}`)
              .join(" · ")}
          </p>
          <ul className="list card" aria-label="Differences">
            {differences.map((d) => {
              const version = d.after ?? d.before;
              const isDir = version?.kind === "dir";
              return (
                <li key={d.path}>
                  <Chip tone={differenceTone[d.difference]}>{differenceText[d.difference]}</Chip>
                  <div className="item-main">
                    <span className="mono" style={{ overflowWrap: "anywhere" }}>
                      {below(path, d.path)}
                      {isDir && "/"}
                    </span>
                  </div>
                  {!isDir && (
                    <span className="small muted">
                      {d.before && bytes(d.before.size)}
                      {d.before && d.after && " → "}
                      {d.after && bytes(d.after.size)}
                    </span>
                  )}
                </li>
              );
            })}
          </ul>
        </>
      )}
    </Dialog>
  );
}

function Crumbs({ path, onOpen }: { path: string; onOpen: (path: string) => void }) {
  const parts = path === "/" ? [] : path.slice(1).split("/");
  return (
    <nav aria-label="Folder" className="crumbs">
      <button type="button" onClick={() => onOpen("/")} disabled={path === "/"}>
        /
      </button>
      {parts.map((part, i) => {
        const to = `/${parts.slice(0, i + 1).join("/")}`;
        const last = i === parts.length - 1;
        return (
          <span key={to}>
            {i > 0 && <span className="faint">/</span>}
            <button
              type="button"
              onClick={() => onOpen(to)}
              disabled={last}
              aria-current={last ? "location" : undefined}
            >
              {part}
            </button>
          </span>
        );
      })}
    </nav>
  );
}

function EntryRow({
  entry,
  source,
  onOpen,
  onHistory,
  onRestore,
  onCopy,
}: {
  entry: CatalogEntry;
  source: Source | undefined;
  onOpen: (path: string) => void;
  onHistory: (path: string) => void;
  onRestore: (path: string, source: Source, folder: boolean) => void;
  /** For another device's files. */
  onCopy?: (path: string, source: Source, folder: boolean) => void;
}) {
  const isDir = entry.kind === "dir";
  const name = nameOf(entry.path);
  return (
    <li>
      <Icon name={isDir ? "folder" : "file"} />
      <div className="item-main">
        <button
          type="button"
          className="link-button item-title"
          onClick={() => (isDir ? onOpen(entry.path) : onHistory(entry.path))}
        >
          {name}
          {isDir && "/"}
        </button>
        <div className="item-sub">
          {isDir ? "Folder" : bytes(entry.size)}
          {entry.mtime != null && ` · modified ${absolute(entry.mtime)}`}
          {` · ${entry.plan}`}
        </div>
      </div>
      {source && (
        <Menu label={`Actions for ${name}`} button="···">
          {(close) => (
            <>
              {!isDir && (
                <button
                  role="menuitem"
                  type="button"
                  onClick={() => {
                    onHistory(entry.path);
                    close();
                  }}
                >
                  Versions
                </button>
              )}
              <a role="menuitem" href={downloadUrl(source, entry.path)} download onClick={close}>
                {isDir ? "Download as zip" : "Download"}
              </a>
              <button
                role="menuitem"
                type="button"
                onClick={() => {
                  onRestore(entry.path, source, isDir);
                  close();
                }}
              >
                Restore…
              </button>
              {onCopy && (
                <button
                  role="menuitem"
                  type="button"
                  onClick={() => {
                    onCopy(entry.path, source, isDir);
                    close();
                  }}
                >
                  Copy to this computer…
                </button>
              )}
            </>
          )}
        </Menu>
      )}
    </li>
  );
}

export function Files() {
  const [local, setLocal] = useState(["#changes","#local"].includes(window.location.hash));
  const [changes, setChanges] = useState(window.location.hash === "#changes");
  const devices = useDevices();
  const config = useConfig();
  const [picked, setPicked] = useState<DeviceId | null>(null);
  const thisDevice = devices.data?.devices.find((d) => d.this)?.device ?? null;
  const device = picked ?? thisDevice;
  const runs = useRuns(device);
  const [path, setPath] = useState(local ? "~" : "/");
  // Until someone picks a folder, a chain of single folders is walked
  // down, so the page opens where the files are.
  const [walking, setWalking] = useState(!local);
  const [run, setRun] = useState<number | null>(null);
  const listing = useListing(local ? null : device, path, run);
  const [history, setHistory] = useState<string | null>(null);
  const [restore, setRestore] = useState<{ path: string; source: Source; folder: boolean } | null>(
    null,
  );
  const [copy, setCopy] = useState<{ path: string; source: Source; folder: boolean } | null>(
    null,
  );
  const [comparing, setComparing] = useState(false);
  const [queued, setQueued] = useState<string | null>(null);
  const [copied, setCopied] = useState<{ path: string; kept: boolean } | null>(null);

  const entries = listing.data?.entries ?? [];
  useEffect(() => {
    if (local || !walking || !listing.data) return;
    const [only, ...more] = listing.data.entries;
    if (only?.kind === "dir" && more.length === 0) setPath(only.path);
    else setWalking(false);
  }, [walking, listing.data, local]);

  const allRuns = runs.data?.runs ?? [];
  const viewed = run === null ? null : (allRuns.find((r) => r.run === run) ?? null);
  // In the latest view each entry comes from its plan's latest run.
  const latestOf = useMemo(() => {
    const map = new Map<string, RunView>();
    for (const r of allRuns) if (!map.has(r.plan)) map.set(r.plan, r);
    return map;
  }, [allRuns]);
  const sourceFor = (entry: CatalogEntry) => {
    const r = viewed ?? latestOf.get(entry.plan);
    return device && r ? sourceOf(device, r) : undefined;
  };

  const open = (to: string) => {
    setWalking(false);
    setPath(to);
  };
  const pickDevice = (to: DeviceId) => {
    setPicked(to);
    setRun(null);
    setPath("/");
    setWalking(true);
    setQueued(null);
    setCopied(null);
  };

  const otherDevices = devices.data?.devices.filter((d) => !d.removed_at) ?? [];
  const failed = devices.error ?? runs.error ?? listing.error;
  const loading = devices.isPending || (device !== null && (runs.isPending || listing.isPending));

  return (
    <>
      <PageHead
        title="Files"
        actions={
          !local && allRuns.length > 0 && (
            <Button onClick={() => setComparing(true)}>Compare runs</Button>
          )
        }
      >
        {local ? "See what the rules cover on this computer." : "Every device’s backed-up files, as any run had them."}
      </PageHead>

      <div className="toolbar">
        <Button aria-pressed={local && !changes} kind={local && !changes ? "primary" : undefined} onClick={() => {
          if (device !== thisDevice || path === "/") open("~");
          setPicked(null);
          setRun(null);
          setChanges(false);
          setLocal(true);
        }}>Local files</Button>
        <Button aria-pressed={local && changes} kind={local && changes ? "primary" : undefined} onClick={() => {
          if (device !== thisDevice) open("~");
          setPicked(null);
          setRun(null);
          setChanges(true);
          setLocal(true);
        }}>Changes</Button>
        <Button aria-pressed={!local} kind={!local ? "primary" : undefined} onClick={() => { if (path === "~") open(config.data?.home ?? "/"); setLocal(false); }}>Saved versions</Button>
      </div>
      {local ? <LocalFiles key={String(changes)} changes={changes} folder={path} open={open} history={(p, owner) => {
        if (owner) pickDevice(owner);
        setLocal(false);
        open(p.slice(0, p.lastIndexOf("/")) || "/");
        setHistory(p);
      }}/> : <>
      <div className="toolbar">
        <Field label="Device">
          {(id) => (
            <select
              id={id}
              value={device ?? ""}
              onChange={(e) => pickDevice(e.target.value)}
              disabled={!devices.data}
            >
              {otherDevices.map((d) => (
                <option key={d.device} value={d.device}>
                  {d.device}
                  {d.this ? " (this computer)" : ""}
                </option>
              ))}
            </select>
          )}
        </Field>
        <Field label="As of">
          {(id) => (
            <select
              id={id}
              value={run ?? ""}
              onChange={(e) => setRun(e.target.value ? Number(e.target.value) : null)}
              disabled={allRuns.length === 0}
            >
              <option value="">The latest run of each plan</option>
              {allRuns.map((r) => (
                <option key={r.run} value={r.run}>
                  Run {r.run} · {r.plan} · {absolute(r.started_at)}
                  {r.held && !r.held.released_at ? " · held" : ""}
                </option>
              ))}
            </select>
          )}
        </Field>
      </div>

      {queued && (
        <Notice
          title={`Restoring ${nameOf(queued)}`}
          action={
            <Link to="/queue" className="btn" data-size="small">
              See the queue
            </Link>
          }
        >
          It runs first in the queue.
        </Notice>
      )}
      {copied && (
        <Notice
          title={
            copied.kept
              ? `Receiving ${nameOf(copied.path)} from ${device}`
              : `Copying ${nameOf(copied.path)}`
          }
          action={
            <Link to={copied.kept ? "/devices" : "/queue"} className="btn" data-size="small">
              {copied.kept ? "See it in Devices" : "See the queue"}
            </Link>
          }
        >
          {copied.kept
            ? `This computer fetches the copies now, and again after each of ${device}'s backups.`
            : "It runs first in the queue."}
        </Notice>
      )}

      {failed ? (
        <ErrorNotice
          error={failed}
          retry={() => {
            void devices.refetch();
            void runs.refetch();
            void listing.refetch();
          }}
        />
      ) : loading || walking ? (
        <Skeleton lines={5} />
      ) : allRuns.length === 0 ? (
        <Empty icon="folder" title="Nothing backed up yet">
          {device === thisDevice
            ? "Once a plan has run, its files show here, with every version."
            : `${device} hasn't backed anything up yet, or this computer hasn't read its records.`}
        </Empty>
      ) : (
        <section className="card">
          <div className="card-head">
            <Crumbs path={path} onOpen={open} />
            {viewed && <Chip tone="accent">Run {viewed.run}</Chip>}
          </div>
          {entries.length === 0 ? (
            <p className="card-body muted">
              {viewed
                ? `Run ${viewed.run} has nothing in this folder.`
                : "The latest runs have nothing in this folder."}
            </p>
          ) : (
            <ul className="list" aria-label={`Files in ${path}`}>
              {path !== "/" && (
                <li>
                  <Icon name="up" />
                  <button
                    type="button"
                    className="link-button"
                    onClick={() => open(path.slice(0, path.lastIndexOf("/")) || "/")}
                  >
                    Up a folder
                  </button>
                </li>
              )}
              {entries.map((entry) => (
                <EntryRow
                  key={`${entry.plan}:${entry.path}`}
                  entry={entry}
                  source={sourceFor(entry)}
                  onOpen={open}
                  onHistory={setHistory}
                  onRestore={(p, source, folder) => setRestore({ path: p, source, folder })}
                  onCopy={
                    device !== thisDevice
                      ? (p, source, folder) => setCopy({ path: p, source, folder })
                      : undefined
                  }
                />
              ))}
            </ul>
          )}
        </section>
      )}

      </>}
      {device && (
        <>
          <HistoryDialog
            device={device}
            path={history}
            onClose={() => setHistory(null)}
            onRestore={(p, source) => {
              setHistory(null);
              setRestore({ path: p, source, folder: false });
            }}
          />
          <CompareDialog
            open={comparing}
            device={device}
            path={path}
            runs={allRuns}
            initial={viewed ?? allRuns[0] ?? null}
            onClose={() => setComparing(false)}
          />
        </>
      )}
      <RestoreDialog target={restore} onClose={() => setRestore(null)} onQueued={setQueued} />
      <CopyDialog target={copy} onClose={() => setCopy(null)} onDone={setCopied} />
    </>
  );
}
