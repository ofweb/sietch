import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ask } from "../api";
import type { LocalEntry, LocalState } from "../api.generated";
import {
  Button,
  Chip,
  Dialog,
  Empty,
  ErrorNotice,
  Icon,
  Skeleton,
  type Tone,
} from "../components/ui";
import { absolute } from "../format";
import { AddDestination } from "./Destinations";
import { useAct, useStatus, useDestinations } from "../queries";
import { RemovableDrive } from "./RemovableDrive";
import { Link } from "../router";

const states: Record<LocalState, [string, Tone?]> = {
  verified: ["Up to date", "ok"],
  disconnected: ["Disconnected", "info"],
  deleted: ["Deleted locally", "warn"],
  no_rule: ["No rule"],
  excluded: ["Excluded"],
  outside_roots: ["Outside scanned folders"],
  received: ["Received copy", "info"],
  unreadable: ["Couldn’t read", "bad"],
  folder: ["Included folder", "info"],
  new: ["New", "warn"],
  changed: ["Changed", "warn"],
  no_change_detected: ["No change detected", "info"],
  unknown: ["Unknown"],
  partial: ["Copies differ", "warn"],
};

function Status({ state }: { state: LocalState }) {
  const [label, tone] = states[state];
  return <Chip tone={tone}>{label}</Chip>;
}

function Protect({ entry }: { entry: LocalEntry }) {
  const client = useQueryClient();
  const status = useStatus(null);
  const destinations = useDestinations();
  const [choice, choose] = useState("");
  const [adding, setAdding] = useState(false);
  const [destination, setDestination] = useState("");
  const [schedule, setSchedule] = useState("daily");
  const [newPlan, setNewPlan] = useState("");
  const create = choice === "+";
  const plan = create ? newPlan.trim() : choice;
  const options = create ? { new_destination: destination, schedule } : {};
  const [saved, remember] = useState<number | null>(null);
  const path = entry.explanation.path;
  const preview = useQuery({
    queryKey: ["protection", path, plan, options],
    queryFn: () =>
      ask({ request: "protect", path, plan, ...options }, "protection_preview"),
    enabled: !!plan && (!create || !!destination) && saved === null && !adding,
    retry: false,
    refetchOnWindowFocus: false,
  });
  const apply = useMutation({
    mutationFn: async () => {
      if (saved === null) {
        const revision = preview.data?.revision;
        if (!revision) throw new Error("Preview this change first");
        const change = await ask(
          { request: "protect", path, plan, ...options, revision },
          "config_saved",
        );
        remember(change.id);
      }
      return ask(
        {
          request: "enqueue",
          job: { kind: "run", plan },
          priority: null,
          wait: false,
        },
        "queued",
      );
    },
    onSettled: () => client.invalidateQueries({ queryKey: ["local_files"] }),
  });
  const undo = useMutation({
    mutationFn: (change: number) =>
      ask(
        { request: "config_revert", change, latest_only: true },
        "config_saved",
      ),
    onSuccess: () => client.invalidateQueries(),
  });
  if (undo.isSuccess)
    return <p>Coverage restored. Saved versions remain available.</p>;
  if (saved !== null)
    return (
      <>
        <p>
          Rule saved.{" "}
          {apply.isSuccess && <Link to="/queue">View queued backup</Link>}
        </p>
        {apply.error && (
          <>
            <ErrorNotice error={apply.error} />
            <Button onClick={() => apply.mutate()}>Retry backup</Button>
          </>
        )}
        <Button
          disabled={apply.isPending || undo.isPending}
          onClick={() => undo.mutate(saved)}
        >
          Undo rule change
        </Button>
        {undo.error && <ErrorNotice error={undo.error} />}
      </>
    );
  if (
    entry.locations.length ||
    ["received", "unreadable", "disconnected"].includes(entry.state)
  )
    return null;
  if (status.error) return <ErrorNotice error={status.error} />;
  if (!status.data) return <Skeleton />;
  if (adding)
    return (
      <>
        <p>
          Adding a destination creates its repository separately. Review file
          coverage afterwards.
        </p>
        <AddDestination
          onDone={(name) => {
            setDestination(name);
            choose("+");
            setAdding(false);
            void destinations.refetch();
          }}
          onCancel={() => setAdding(false)}
        />
      </>
    );
  return (
    <>
      <label>
        Back up to
        <select
          value={choice}
          disabled={apply.isPending}
          onChange={(ev) => {
            choose(ev.target.value);
            apply.reset();
          }}
        >
          <option value="">Choose a destination and schedule</option>
          {status.data.plans.map((p) => (
            <option key={p.plan} value={p.plan}>
              {p.destination} · {p.schedule} ({p.plan})
            </option>
          ))}
          <option value="+">New schedule…</option>
        </select>
      </label>
      {destinations.error && <ErrorNotice error={destinations.error} />}
      {create && (
        <fieldset className="form" disabled={apply.isPending}>
          <legend>New backup plan</legend>
          <label>
            Destination
            <select
              value={destination}
              onChange={(ev) => setDestination(ev.target.value)}
            >
              <option value="">Choose a destination</option>
              {destinations.data?.destinations.map((d) => (
                <option key={d.name}>{d.name}</option>
              ))}
            </select>
          </label>
          <label>
            Plan name
            <input
              value={newPlan}
              onChange={(ev) => setNewPlan(ev.target.value)}
            />
          </label>
          <label>
            Schedule
            <select
              value={schedule}
              onChange={(ev) => setSchedule(ev.target.value)}
            >
              {["manual", "hourly", "daily", "weekly"].map((s) => (
                <option key={s}>{s}</option>
              ))}
            </select>
          </label>
        </fieldset>
      )}
      <Button
        size="small"
        disabled={apply.isPending}
        onClick={() => setAdding(true)}
      >
        Add destination
      </Button>
      {preview.error && <ErrorNotice error={preview.error} />}
      {preview.isFetching && <Skeleton />}
      {preview.data && !preview.error && !preview.isFetching && (
        <>
          <p>
            {preview.data.folder
              ? "Include this folder and its contents, preserving later exclusions."
              : "Include only this path."}{" "}
            The entire {plan} plan will run now, then follow its{" "}
            {preview.data.schedule} schedule. {preview.data.retention}.
          </p>
          {preview.data.folder && (
            <details>
              <summary>
                {preview.data.selected_paths} selected paths including folders ·
                Preview up to 12
              </summary>
              <ul>
                {preview.data.sample.map((p) => (
                  <li className="mono" key={p}>
                    {p}
                  </li>
                ))}
              </ul>
            </details>
          )}
          {preview.data.overrides_exclusion && (
            <strong>This will override an exclusion for this file.</strong>
          )}
          <Button
            kind="primary"
            busy={apply.isPending}
            onClick={() => apply.mutate()}
          >
            Save and back up
          </Button>
        </>
      )}
      {apply.error && <ErrorNotice error={apply.error} />}
    </>
  );
}

function Verify({ path, plan }: { path: string; plan: string }) {
  const client = useQueryClient();
  const check = useMutation({
    onSuccess: () => client.invalidateQueries({ queryKey: ["local_files"] }),
    mutationFn: () =>
      ask({ request: "verify_file", path, plan }, "file_verified"),
  });
  return (
    <div>
      <Button
        size="small"
        busy={check.isPending}
        onClick={() => check.mutate()}
      >
        Verify contents
      </Button>{" "}
      {check.data && (
        <Chip tone={check.data.equal ? "ok" : "warn"}>
          {check.data.equal ? "Verified" : "Contents differ"} · Run{" "}
          {check.data.run}
        </Chip>
      )}
      {check.error && <ErrorNotice error={check.error} />}
    </div>
  );
}

function Details({
  entry,
  close,
  history,
}: {
  entry: LocalEntry;
  close: () => void;
  history: (path: string, owner?: string) => void;
}) {
  const act = useAct();
  const e = entry.explanation;
  const status = useStatus(null);
  return (
    <Dialog
      open
      title="Backup coverage"
      onClose={close}
      actions={<Button onClick={close}>Close</Button>}
    >
      <div className="stack local-detail">
        <strong className="mono">{e.path}</strong>
        <div>
          <Status state={entry.state} />
        </div>
        {entry.state === "outside_roots" && (
          <p>This path matches a rule but the backup walk cannot reach it.</p>
        )}
        {entry.state === "no_change_detected" && (
          <p>
            Size and modification time match. File contents have not been
            verified.
          </p>
        )}
        {entry.state === "disconnected" || entry.state === "unreadable" ? (
          <p>
            Reconnect the original drive or check access before inspecting
            coverage.
          </p>
        ) : entry.original ? (
          <p>
            This copy comes from {entry.original[0]}. Back up the original
            there.
          </p>
        ) : e.matches.length === 0 ? (
          <p>No rule matches this path.</p>
        ) : (
          <ol>
            {e.matches.map(({ rule, via, action }) => (
              <li key={rule.position}>
                <a href={`/rules#rule-${rule.position}`}>
                  #{rule.position} {rule.name}
                </a>{" "}
                · {action ?? "Adjust plans"} {via && <>via {via}</>}
                {rule.position === e.decided_by?.position && (
                  <strong> · Deciding rule</strong>
                )}
              </li>
            ))}
          </ol>
        )}
        <Link to="/rules">Review rules</Link>
        {entry.state === "deleted" ? (
          <p>
            The original is missing. The next complete snapshot will reflect the
            deletion. Older versions follow the plan’s retention policy. If the
            plan is now empty, restore a copy or review coverage.
          </p>
        ) : (
          <Protect entry={entry} />
        )}
        {entry.locations.length > 1 && (
          <p>
            {
              entry.locations.filter(
                (l) =>
                  l.state === "no_change_detected" || l.state === "verified",
              ).length
            }{" "}
            of {entry.locations.length} copies match by size and modification
            time.
          </p>
        )}
        {entry.locations.map(({ plan, destination, state, retention }) => {
          const job = status.data?.plans.find((p) => p.plan === plan);
          return (
            <div className="stack" key={plan}>
              <div>
                {plan} → {destination} · Rule #
                {e.plans.find((p) => p.plan === plan)?.by.position}{" "}
                <Status state={state} />
              </div>
              {job && (
                <div className="small">
                  {job.schedule} · {retention} ·{" "}
                  {job.disconnected
                    ? "Waiting for drive"
                    : job.next.kind === "at"
                      ? "Next run " + absolute(job.next.at)
                      : job.next.kind === "now"
                        ? "Due now"
                        : "Run on demand"}
                </div>
              )}
              {e.kind === "file" &&
                state !== "deleted" &&
                entry.saved.some(
                  (s) => s.plan === plan && s.destination === destination,
                ) && <Verify key={state} path={e.path} plan={plan} />}
              <div>
                <Button
                  disabled={act.isPending}
                  onClick={() =>
                    act.mutate({
                      request: "enqueue",
                      job: { kind: "run", plan },
                      priority: null,
                      wait: false,
                    })
                  }
                >
                  Back up entire plan · {plan}
                </Button>
              </div>
            </div>
          );
        })}
        {act.isSuccess && <Link to="/queue">Backup queued · View queue</Link>}
        {act.error && <ErrorNotice error={act.error} />}
        {entry.saved.map((copy) => (
          <div key={copy.plan}>
            {copy.destination} · Saved {absolute(copy.since)}
          </div>
        ))}
        {entry.original ? (
          <Button
            onClick={() => history(entry.original![1], entry.original![0])}
          >
            Saved versions on {entry.original[0]}
          </Button>
        ) : (
          <Button onClick={() => history(e.path)}>Saved versions</Button>
        )}
      </div>
    </Dialog>
  );
}

export function LocalFiles({
  folder,
  open,
  history,
  changes,
}: {
  changes: boolean;
  folder: string;
  open: (path: string) => void;
  history: (path: string, owner?: string) => void;
}) {
  const client = useQueryClient();
  const [cancelled, setCancelled] = useState(false);
  const [drive, setDrive] = useState(false);
  const [filter, setFilter] = useState<LocalState | null>(null);
  const [offset, setOffset] = useState(0);
  const [selected, select] = useState<string | null>(null);
  const queryKey = ["local_files", changes, folder, offset, filter];
  const query = useQuery({
    queryKey,
    enabled: !cancelled,
    queryFn: ({ signal }) =>
      ask(
        changes
          ? { request: "changes", offset, filter }
          : { request: "local_files", folder, offset },
        "local_files",
        signal,
      ),
    refetchInterval: 60_000,
  });
  const view = query.data;
  const path = view?.folder ?? folder;
  const details = view?.entries.find(
    (row) => row.explanation.path === selected,
  );
  const go = (to: string) => {
    setOffset(0);
    select(null);
    open(to);
  };
  return (
    <>
      {drive && <RemovableDrive folder={path} close={() => setDrive(false)} />}
      <div className="toolbar">
        {!changes && (
          <>
            <Button onClick={() => go("~")}>Home folder</Button>
            <Button
              disabled={path === "/"}
              onClick={() => go(path.slice(0, path.lastIndexOf("/")) || "/")}
            >
              Up a folder
            </Button>
            <Button onClick={() => setDrive(true)}>Removable drive</Button>
          </>
        )}
        {changes && (
          <label>
            Show changes
            <select
              value={filter ?? ""}
              onChange={(event) => {
                setCancelled(false);
                setFilter((event.target.value || null) as LocalState | null);
                setOffset(0);
                select(null);
              }}
            >
              <option value="">All changes</option>
              <option value="new">New</option>
              <option value="changed">Changed</option>
              <option value="deleted">Deleted locally</option>
              <option value="partial">Copies differ</option>
              <option value="unknown">Unknown</option>
            </select>
          </label>
        )}
        {changes && query.isFetching ? (
          <>
            <span role="status">Scanning selected folders…</span>
            <Button
              onClick={() => {
                setCancelled(true);
                void client.cancelQueries({ queryKey, exact: true });
              }}
            >
              Cancel scan
            </Button>
          </>
        ) : (
          <Button
            busy={query.isFetching}
            onClick={() => {
              if (cancelled) setCancelled(false);
              else void query.refetch();
            }}
          >
            Refresh
          </Button>
        )}
      </div>
      {!changes && <div className="mono local-detail">{path}</div>}
      {cancelled ? (
        <p role="status">Scan cancelled. Refresh to check for changes.</p>
      ) : query.isPending ? (
        <Skeleton />
      ) : query.error ? (
        <ErrorNotice error={query.error} retry={() => void query.refetch()} />
      ) : (
        view && (
          <>
            {view.warnings.map((w, index) => (
              <div key={index} role="alert">
                {w}
              </div>
            ))}
            {changes && (
              <strong>
                {view.total} paths to review{" "}
                {view.warnings.length > 0 && "· Incomplete scan"}
              </strong>
            )}
            <div className="small muted">
              Scanned {absolute(view.scanned)} · This computer{" "}
              {!changes && <>· {view.total} items</>}
            </div>
            {!view.entries.length ? (
              <Empty
                icon="folder"
                title={
                  offset
                    ? "No more files"
                    : !changes
                      ? "This folder is empty"
                      : view.warnings.length
                        ? "Scan incomplete"
                        : filter
                          ? "No changes match this filter"
                          : "No pending changes detected"
                }
              />
            ) : (
              <ul className="card local-entries" aria-label="Local files">
                {view.entries.map(({ explanation: e, state }) => {
                  const dir = e.kind === "dir";
                  return (
                    <li key={e.path}>
                      <button
                        className="local-path"
                        onClick={() =>
                          dir &&
                          state !== "disconnected" &&
                          state !== "unreadable"
                            ? go(e.path)
                            : select(e.path)
                        }
                      >
                        <Icon name={dir ? "folder" : "file"} />
                        {changes ? e.path : e.path.split("/").pop()}
                        {dir && "/"}
                      </button>
                      <Status state={state} />
                      <Button size="small" onClick={() => select(e.path)}>
                        Show why
                      </Button>
                    </li>
                  );
                })}
              </ul>
            )}
            <div className="toolbar">
              {offset > 0 && (
                <Button onClick={() => setOffset(Math.max(0, offset - 200))}>
                  Previous
                </Button>
              )}
              {view.more && (
                <Button onClick={() => setOffset(offset + view.entries.length)}>
                  Next
                </Button>
              )}
            </div>
            {details && (
              <Details
                entry={details}
                close={() => select(null)}
                history={history}
              />
            )}
          </>
        )
      )}
    </>
  );
}
