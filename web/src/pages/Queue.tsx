// What runs, what waits and in which order, and what ran lately. Order is
// changed with arrows and the position menu; nothing is dragged.

import { useState } from "react";

import { oneLine } from "../api";
import type { JobPriority, JobView, QueueView, UnixTime } from "../api.generated";
import {
  Button,
  Chip,
  Confirm,
  Empty,
  ErrorNotice,
  Icon,
  IconButton,
  Menu,
  Notice,
  PageHead,
  Skeleton,
  Transfer,
  type Tone,
} from "../components/ui";
import { absolute, bytes, count, jobTitle, relative, waitingBecause } from "../format";
import { useAct, useQueue, useStatus } from "../queries";

const priorities: { value: JobPriority; label: string }[] = [
  { value: "urgent", label: "Urgent" },
  { value: "normal", label: "Normal" },
  { value: "background", label: "Background" },
];

const finishedTone: Record<string, Tone | undefined> = {
  succeeded: "ok",
  incomplete: "warn",
  failed: "bad",
  cancelled: undefined,
};

const finishedText: Record<string, string> = {
  succeeded: "Done",
  incomplete: "Done, some files unread",
  failed: "Failed",
  cancelled: "Cancelled",
};

function PriorityChip({ job }: { job: JobView }) {
  const changed = job.priority !== job.queued_as;
  const raised =
    priorities.findIndex((p) => p.value === job.priority) <
    priorities.findIndex((p) => p.value === job.queued_as);
  return (
    <Chip tone={job.priority === "urgent" ? "accent" : undefined}>
      {job.priority}
      {changed && ` · ${raised ? "raised" : "lowered"} from ${job.queued_as}`}
    </Chip>
  );
}

function CancelButton({ job }: { job: JobView }) {
  const act = useAct();
  const [asking, setAsking] = useState(false);
  return (
    <>
      <IconButton
        icon="x"
        label={`Cancel ${jobTitle(job)}`}
        disabled={job.cancelling}
        onClick={() => setAsking(true)}
      />
      <Confirm
        open={asking}
        title="Cancel this job?"
        confirm="Cancel job"
        danger
        busy={act.isPending}
        onCancel={() => setAsking(false)}
        onConfirm={() =>
          act.mutate({ request: "cancel", job: job.id }, { onSettled: () => setAsking(false) })
        }
      >
        <p>
          {jobTitle(job)} stops{job.state === "running" ? " at once" : ""}. The destination stays
          as it was; anything uploaded so far is tidied up by the next cleanup.
        </p>
      </Confirm>
    </>
  );
}

function Running({ job }: { job: JobView }) {
  const progress = job.progress;
  return (
    <li data-testid={`job-${job.id}`}>
      <div className="item-main stack" style={{ gap: 6 }}>
        <div className="row">
          <span className="item-title">{jobTitle(job)}</span>
          {job.cancelling ? <Chip tone="warn">Stopping…</Chip> : <Chip tone="accent">Running</Chip>}
        </div>
        <Transfer label="In progress" />
        <div className="item-sub">
          {progress
            ? `${count(progress.files_read, "file")} · ${bytes(progress.bytes_read)} read`
            : "Starting…"}
          {progress?.current && (
            <div className="mono faint" style={{ overflowWrap: "anywhere" }}>
              {progress.current}
            </div>
          )}
        </div>
      </div>
      <CancelButton job={job} />
    </li>
  );
}

function Waiting({
  job,
  first,
  last,
}: {
  job: JobView;
  first: boolean;
  last: boolean;
}) {
  const act = useAct();
  const move = (to: "up" | "down" | "next" | "end") =>
    act.mutate({ request: "move", job: job.id, to });
  return (
    <li data-testid={`job-${job.id}`}>
      <Menu label={`Position of ${jobTitle(job)}`} button={`#${job.position ?? "?"}`}>
        {(close) => (
          <>
            <button
              role="menuitem"
              type="button"
              onClick={() => {
                move("next");
                close();
              }}
            >
              Run next in its priority
            </button>
            <button
              role="menuitem"
              type="button"
              onClick={() => {
                move("end");
                close();
              }}
            >
              Move to the end
            </button>
            <div className="menu-label">Priority for this job</div>
            {priorities.map((p) => (
              <button
                key={p.value}
                role="menuitemradio"
                type="button"
                aria-checked={job.priority === p.value}
                onClick={() => {
                  act.mutate({ request: "prioritize", job: job.id, priority: p.value });
                  close();
                }}
              >
                {p.label}
              </button>
            ))}
          </>
        )}
      </Menu>
      <div className="item-main">
        <div className="row">
          <span className="item-title">{jobTitle(job)}</span>
          <PriorityChip job={job} />
          {job.interrupted && <Chip tone="warn">Starts again</Chip>}
        </div>
        <div className="item-sub">{waitingBecause(job.blocked)}</div>
      </div>
      <div className="row" style={{ gap: 4 }}>
        <IconButton
          icon="up"
          label={`Move ${jobTitle(job)} up`}
          disabled={first || act.isPending}
          onClick={() => move("up")}
        />
        <IconButton
          icon="down"
          label={`Move ${jobTitle(job)} down`}
          disabled={last || act.isPending}
          onClick={() => move("down")}
        />
        <CancelButton job={job} />
      </div>
    </li>
  );
}

function summary(job: JobView): string | undefined {
  const result = job.result;
  if (!result) return undefined;
  switch (result.result) {
    case "run":
      return `${count(result.files_new, "new file")}, ${count(result.files_changed, "changed file")} · ${bytes(result.data_added)} added`;
    case "cleanup":
      return `kept ${count(result.kept.length, "snapshot")}, removed ${result.removed.length}`;
    case "restore":
      return `${count(result.files, "file")} · ${bytes(result.size)}`;
  }
}

function Finished({ job, now }: { job: JobView; now: UnixTime }) {
  const act = useAct();
  const text = summary(job);
  return (
    <li data-testid={`job-${job.id}`}>
      <div className="item-main">
        <div className="row">
          <span className="item-title">{jobTitle(job)}</span>
          <Chip tone={finishedTone[job.state]}>{finishedText[job.state] ?? job.state}</Chip>
        </div>
        <div className="item-sub">
          {job.finished_at && (
            <span title={absolute(job.finished_at)}>{relative(job.finished_at, now)}</span>
          )}
          {text && <> · {text}</>}
        </div>
        {job.error && (
          <div className="item-sub" style={{ color: "var(--bad)" }}>
            {oneLine(job.error)}
          </div>
        )}
      </div>
      {job.state !== "succeeded" && (
        <Button
          size="small"
          busy={act.isPending}
          onClick={() => act.mutate({ request: "retry", job: job.id })}
        >
          <Icon name="retry" />
          Retry
        </Button>
      )}
    </li>
  );
}

function Lists({ queue, now }: { queue: QueueView; now: UnixTime }) {
  if (!queue.running.length && !queue.waiting.length && !queue.finished.length) {
    return (
      <div className="card">
        <Empty icon="queue" title="Nothing has run yet">
          Plans queue a job when they're due; backing up a plan by hand from the Overview does
          too.
        </Empty>
      </div>
    );
  }
  return (
    <>
      <h2 className="section-title plate" data-fill="">Running</h2>
      <section className="card" aria-label="Running">
        {queue.running.length ? (
          <ul className="list">
            {queue.running.map((job) => (
              <Running key={job.id} job={job} />
            ))}
          </ul>
        ) : (
          <div className="card-body muted small">Nothing is running.</div>
        )}
      </section>
      <h2 className="section-title plate" data-fill="">Waiting</h2>
      <section className="card" aria-label="Waiting">
        {queue.waiting.length ? (
          <ul className="list">
            {queue.waiting.map((job, i) => {
              const before = queue.waiting[i - 1];
              const after = queue.waiting[i + 1];
              return (
                <Waiting
                  key={job.id}
                  job={job}
                  first={!before || before.priority !== job.priority}
                  last={!after || after.priority !== job.priority}
                />
              );
            })}
          </ul>
        ) : (
          <div className="card-body muted small">Nothing is waiting.</div>
        )}
      </section>
      {queue.finished.length > 0 && (
        <>
          <h2 className="section-title plate" data-fill="">Finished</h2>
          <section className="card" aria-label="Finished">
            <ul className="list">
              {queue.finished.map((job) => (
                <Finished key={job.id} job={job} now={now} />
              ))}
            </ul>
          </section>
        </>
      )}
    </>
  );
}

export function Queue() {
  const queue = useQueue();
  const status = useStatus(null);
  const act = useAct();
  const paused = queue.data?.paused ?? false;
  const now = status.data?.now ?? Math.floor(Date.now() / 1000);
  return (
    <>
      <PageHead
        title="Queue"
        actions={
          queue.data && (
            <Button
              busy={act.isPending}
              onClick={() => act.mutate({ request: paused ? "resume" : "pause" })}
            >
              <Icon name={paused ? "play" : "pause"} />
              {paused ? "Resume" : "Pause"}
            </Button>
          )
        }
      >
        This computer's jobs: one at a time per destination.
      </PageHead>
      <div className="stack">
        {paused && (
          <Notice tone="warn" title="The queue is paused">
            Running jobs finish; nothing new starts until you resume.
          </Notice>
        )}
        {act.isError && <ErrorNotice error={act.error} />}
        {queue.isPending && <Skeleton lines={4} />}
        {queue.isError && <ErrorNotice error={queue.error} retry={() => void queue.refetch()} />}
        {queue.data && <Lists queue={queue.data} now={now} />}
      </div>
    </>
  );
}
