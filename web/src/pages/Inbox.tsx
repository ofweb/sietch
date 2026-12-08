// What needs looking at, on every computer: the alerts each device
// publishes (failing plans, held runs, failed checks), overdue plans,
// silent devices, broken config, and receives that failed or left files
// alone.

import { useState } from "react";

import type { DeviceId, InboxItem, PlanId, UnixTime } from "../api.generated";
import {
  Button,
  Confirm,
  Empty,
  ErrorNotice,
  Icon,
  PageHead,
  Skeleton,
} from "../components/ui";
import { absolute, commonFolder, count, relative, sentence } from "../format";
import { useAct, useComparison, useInbox, useRuns } from "../queries";
import { Link } from "../router";

type Held = Extract<InboxItem, { kind: "run_held" }>;

/** The files the held run changed or lost, against the plan's run before. */
function WhatChanged({ device, plan, run }: { device: DeviceId; plan: PlanId; run: number }) {
  const runs = useRuns(device);
  const before = runs.data?.runs.find((r) => r.plan === plan && r.run < run);
  const compared = useComparison(device, "/", before ? { from: before.run, to: run } : null);
  if (runs.isPending || (before && compared.isPending)) return <Skeleton lines={3} />;
  if (runs.isError || compared.isError) {
    return <ErrorNotice error={runs.error ?? compared.error} />;
  }
  const differences = (compared.data?.differences ?? []).filter(
    (d) => d.difference !== "added" && (d.before ?? d.after)?.kind !== "dir",
  );
  if (differences.length === 0) return null;
  const shown = differences.slice(0, 6);
  const folder = commonFolder(differences.map((d) => d.path));
  const inFolder = (path: string) => (folder === "/" ? path : path.slice(folder.length + 1));
  return (
    <div className="stack" style={{ gap: 4 }}>
      <span className="small muted">
        Since run {before?.run} ({absolute(before?.started_at ?? 0)}), in{" "}
        <span className="mono">{folder}</span>:
      </span>
      <ul className="small mono" style={{ margin: 0, paddingLeft: 18 }} data-testid="held-changes">
        {shown.map((d) => (
          <li key={d.path}>
            {inFolder(d.path)} {d.difference === "removed" ? "(gone)" : "(changed)"}
          </li>
        ))}
      </ul>
      {differences.length > shown.length && (
        <span className="small muted">and {differences.length - shown.length} more</span>
      )}
    </div>
  );
}

function Release({ item, onClose }: { item: Held | null; onClose: () => void }) {
  const act = useAct();
  return (
    <Confirm
      open={item !== null}
      title={item ? `Release run ${item.run} of ${item.plan}?` : "Release"}
      confirm="Release"
      busy={act.isPending}
      onCancel={onClose}
      onConfirm={() => {
        if (!item) return;
        act.mutate({ request: "run_release", run: item.run }, { onSuccess: onClose });
      }}
    >
      {item && (
        <div className="stack" style={{ gap: 10 }}>
          <p style={{ margin: 0 }}>
            If you changed these files yourself, release the run: cleanup goes by the plan's
            retention again, and may remove the snapshots from before it. If you didn't, don't:
            something else changed them, and those snapshots hold them as they were.
          </p>
          <WhatChanged device={item.device} plan={item.plan} run={item.run} />
          {act.isError && <ErrorNotice error={act.error} />}
        </div>
      )}
    </Confirm>
  );
}

function since(time: UnixTime | null | undefined, now: UnixTime): string {
  return time ? `Last backed up ${relative(time, now)}.` : "It has never been backed up.";
}

function Item({
  item,
  now,
  here,
  release,
}: {
  item: InboxItem;
  now: UnixTime;
  here: string;
  release: (item: Held) => void;
}) {
  const act = useAct();
  const own = "device" in item && item.device === here;
  const runNow =
    own && (item.kind === "plan_failed" || item.kind === "plan_stale") ? (
      <Button
        size="small"
        busy={act.isPending}
        onClick={() =>
          act.mutate({ request: "enqueue", job: { kind: "run", plan: item.plan }, wait: false })
        }
      >
        <Icon name="play" />
        Back up now
      </Button>
    ) : null;
  let title: string;
  let detail: string;
  let tone: "bad" | "warn" = "bad";
  switch (item.kind) {
    case "config_problem":
      tone = "bad";
      title = `${item.device}: the config can't be read`;
      detail = item.problem.message;
      break;
    case "plan_failed":
      tone = "bad";
      title = `${item.plan} on ${item.device} ${item.failures === 1 ? "failed" : `failed ${item.failures} times`}`;
      detail = [
        item.error && sentence(item.error.message),
        item.failures > 1 ? `Failing since ${relative(item.since, now)}.` : "",
        since(item.last_success, now),
      ]
        .filter(Boolean)
        .join(" ");
      break;
    case "run_held": {
      tone = "bad";
      const affected = item.changed + item.removed;
      const percent = item.before ? Math.floor((affected * 100) / item.before) : 0;
      title = `Run ${item.run} of ${item.plan} on ${item.device} is held`;
      detail =
        `${affected.toLocaleString()} of its ${count(item.before, "file")} changed or went (${percent}%) ` +
        `since the run before, ${relative(item.started_at, now)}. Cleanup keeps every snapshot ` +
        `from before it until it's released.` +
        (own ? "" : ` Only ${item.device} can release it.`);
      break;
    }
    case "check_failed":
      tone = "bad";
      title = `The check of ${item.destination} on ${item.device} found problems`;
      detail = [item.error && sentence(item.error.message), `Checked ${relative(item.at, now)}.`]
        .filter(Boolean)
        .join(" ");
      break;
    case "plan_stale":
      tone = "warn";
      title = `${item.plan} on ${item.device} is overdue`;
      detail = `It hasn't succeeded for a day past when it was due. ${since(item.last_success, now)}`;
      break;
    case "receive_failed":
      tone = "bad";
      title = `Receiving ${item.receive} from ${item.from} failed`;
      detail = [item.error.message, item.at ? `Tried ${relative(item.at, now)}.` : ""]
        .filter(Boolean)
        .join(" ");
      break;
    case "receive_in_the_way": {
      tone = "warn";
      const inTheWay = item.in_the_way ?? [];
      const failed = item.failed ?? [];
      const n = inTheWay.length + failed.length;
      title = `${item.receive} from ${item.from}: ${n === 1 ? "1 file needs" : `${n} files need`} looking at`;
      detail = [
        ...inTheWay.map(
          (entry) =>
            `${entry.path}: ${entry.why === "changed" ? "changed here, so it is no longer a copy" : "a file of this computer's is in the way"}.`,
        ),
        ...failed.map((entry) => `${entry.path}: ${entry.error}.`),
      ].join(" ");
      break;
    }
    case "device_stale":
      tone = "warn";
      title = `${item.device} hasn't been heard from`;
      detail = item.seen_at
        ? `Last seen ${relative(item.seen_at, now)} (${absolute(item.seen_at)}). It may be off, asleep or broken.`
        : "It has never written anything to a destination.";
      break;
  }
  return (
    <li data-testid={`inbox-${item.kind}`}>
      <span style={{ color: `var(--${tone})`, display: "flex" }}>
        <Icon name="alert" />
      </span>
      <div className="item-main">
        <div className="item-title">{title}</div>
        <div className="item-sub">{detail}</div>
      </div>
      {runNow}
      {own && item.kind === "run_held" && (
        <Button size="small" onClick={() => release(item)}>
          Release…
        </Button>
      )}
      {own && item.kind === "check_failed" && (
        <Button
          size="small"
          busy={act.isPending}
          onClick={() =>
            act.mutate({
              request: "enqueue",
              job: { kind: "check", destination: item.destination },
              wait: false,
            })
          }
        >
          <Icon name="play" />
          Check again
        </Button>
      )}
      {item.kind === "receive_failed" && (
        <Button
          size="small"
          busy={act.isPending}
          onClick={() =>
            act.mutate({
              request: "enqueue",
              job: { kind: "receive", receive: item.receive },
              wait: false,
            })
          }
        >
          <Icon name="play" />
          Try again
        </Button>
      )}
      {(item.kind === "device_stale" || item.kind === "receive_in_the_way") && (
        <Link to="/devices" className="btn" data-size="small">
          Devices
        </Link>
      )}
    </li>
  );
}

export function Inbox() {
  const inbox = useInbox();
  const [releasing, setReleasing] = useState<Held | null>(null);
  return (
    <>
      <PageHead title="Inbox">Problems on any of your computers, most pressing first.</PageHead>
      <div className="stack">
        {inbox.isPending && <Skeleton lines={3} />}
        {inbox.isError && <ErrorNotice error={inbox.error} retry={() => void inbox.refetch()} />}
        {inbox.data && inbox.data.items.length === 0 && (
          <div className="card">
            <Empty icon="check" title="All good">
              Every plan on every computer ran when it should have.
            </Empty>
          </div>
        )}
        {inbox.data && inbox.data.items.length > 0 && (
          <section className="card" aria-label="Inbox">
            <ul className="list">
              {inbox.data.items.map((item, i) => (
                <Item
                  key={i}
                  item={item}
                  now={inbox.data.now}
                  here={inbox.data.device}
                  release={setReleasing}
                />
              ))}
            </ul>
          </section>
        )}
      </div>
      <Release item={releasing} onClose={() => setReleasing(null)} />
    </>
  );
}
