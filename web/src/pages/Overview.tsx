// Every device and its plans: is everything backed up, and if not, why.

import { oneLine } from "../api";
import type { DeviceView, JobView, PlanView, StatusView, UnixTime } from "../api.generated";
import {
  Button,
  Chip,
  Empty,
  ErrorNotice,
  Icon,
  Notice,
  PageHead,
  Skeleton,
  Transfer,
  type Tone,
} from "../components/ui";
import { absolute, bytes, count, nextRun, relative, waitingBecause } from "../format";
import { useAct, useDevices, useInbox, useStatus } from "../queries";
import { Link } from "../router";

function planState(plan: PlanView, now: UnixTime): { tone?: Tone; text: string } {
  if (plan.job?.state === "running") return { tone: "accent", text: "Backing up now" };
  if (plan.disconnected && !plan.failures) return { tone: "info", text: "Drive disconnected" };
  if (plan.job?.state === "waiting" && !plan.failures) return { tone: "info", text: "Waiting to run" };
  if (plan.failures > 0) {
    return { tone: "bad", text: plan.failures === 1 ? "Last run failed" : `Failed ${plan.failures}×` };
  }
  if (plan.stale) return { tone: "warn", text: "Overdue" };
  if (plan.last_success) {
    return { tone: "ok", text: `Backed up ${relative(plan.last_success, now)}` };
  }
  return { text: "Not backed up yet" };
}

function Progress({ job }: { job: JobView }) {
  const progress = job.progress;
  return (
    <div className="stack" style={{ gap: 4, width: "100%" }}>
      <Transfer label="Backing up" />
      <span className="item-sub">
        {progress
          ? `${count(progress.files_read, "file")} · ${bytes(progress.bytes_read)} read`
          : "Starting…"}
      </span>
    </div>
  );
}

function PlanRow({
  plan,
  status,
  ownDevice,
  held,
}: {
  plan: PlanView;
  status: StatusView;
  ownDevice: boolean;
  /** Its runs that are held and not released yet. */
  held: number[];
}) {
  const act = useAct();
  const state = planState(plan, status.now);
  const busy = plan.job !== undefined && plan.job !== null;
  return (
    <li data-testid={`plan-${plan.plan}`} data-failed={plan.failures > 0 || undefined}>
      <div className="item-main">
        <div className="row" style={{ gap: 10 }}>
          <span className="item-title">{plan.plan}</span>
          <Chip tone={state.tone}>{state.text}</Chip>
          {held.length > 0 && (
            <Link to="/inbox" className="chip" data-tone="bad" data-testid="held-chip">
              {held.length === 1 ? `Run ${held[0]} held` : `${held.length} runs held`}
            </Link>
          )}
        </div>
        <div className="item-sub">
          to {plan.destination} · {plan.schedule}
          {!busy && <> · next run {nextRun(plan.next, status.now)}</>}
          {plan.last_success && state.tone !== "ok" && (
            <span title={absolute(plan.last_success)}>
              {" "}
              · last success {relative(plan.last_success, status.now)}
            </span>
          )}
        </div>
        {plan.job?.state === "waiting" && (
          <div className="item-sub">{waitingBecause(plan.job.blocked)}</div>
        )}
        {plan.last_error && plan.failures > 0 && (
          <div className="hazard">{oneLine(plan.last_error)}</div>
        )}
      </div>
      {plan.job?.state === "running" && <Progress job={plan.job} />}
      {ownDevice && !busy && (
        <Button
          size="small"
          busy={act.isPending}
          onClick={() =>
            act.mutate({ request: "enqueue", job: { kind: "run", plan: plan.plan }, wait: false })
          }
        >
          <Icon name="play" />
          Back up now
        </Button>
      )}
    </li>
  );
}

function DeviceCard({ device, held }: { device: DeviceView; held: Map<string, number[]> }) {
  const status = useStatus(device.this ? null : device.device);
  const now = status.data?.now;
  return (
    <section className="card" aria-label={device.device} data-testid={`device-${device.device}`}>
      <div className="card-head">
        <h2 className="plate" data-fill={device.this ? "" : undefined}>
          {device.device}
        </h2>
        {device.this ? (
          <Chip tone="accent">This computer</Chip>
        ) : device.seen_at && now ? (
          <span className="small muted" title={absolute(device.seen_at)}>
            seen {relative(device.seen_at, now)}
          </span>
        ) : (
          <span className="small muted">not heard from yet</span>
        )}
        {device.stale && <Chip tone="warn">Not heard from for a while</Chip>}
        {status.data?.paused && <Chip tone="warn">Queue paused</Chip>}
        <span className="spacer" />
        {!device.this && <span className="small faint">read-only</span>}
      </div>
      {status.isPending && (
        <div className="card-body">
          <div className="skeleton" style={{ height: 14, width: "70%" }} />
        </div>
      )}
      {status.isError && (
        <div className="card-body">
          <ErrorNotice error={status.error} retry={() => void status.refetch()} />
        </div>
      )}
      {status.data?.config_problem && (
        <div className="card-body">
          <Notice tone="bad" title="The config can't be read">
            {status.data.config_problem.message}
          </Notice>
        </div>
      )}
      {status.data && status.data.plans.length === 0 && (
        <div className="card-body muted small">
          {device.this ? "No plans yet." : "It has no plans."}
        </div>
      )}
      {status.data && status.data.plans.length > 0 && (
        <ul className="list">
          {status.data.plans.map((plan) => (
            <PlanRow
              key={plan.plan}
              plan={plan}
              status={status.data}
              ownDevice={Boolean(device.this)}
              held={held.get(`${device.device}/${plan.plan}`) ?? []}
            />
          ))}
        </ul>
      )}
    </section>
  );
}

/** This computer's plans at a glance, before the detail. */
function Readouts({ status }: { status: StatusView }) {
  const plans = status.plans;
  const failing = plans.filter((p) => p.failures > 0).length;
  const running = plans.filter((p) => p.job?.state === "running").length;
  const overdue = plans.filter((p) => p.stale && p.failures === 0).length;
  const fine = plans.filter((p) => p.last_success && !p.disconnected && p.failures === 0 && !p.stale).length;
  return (
    <dl className="readouts" aria-label="This computer's plans" data-testid="readouts">
      <div className="readout" data-tone={fine === plans.length ? "ok" : undefined}>
        <dt>Backed up</dt>
        <dd>
          {fine}/{plans.length}
        </dd>
      </div>
      <div className="readout" data-tone={failing > 0 ? "bad" : undefined}>
        <dt>Failing</dt>
        <dd>{failing}</dd>
      </div>
      <div className="readout" data-tone={overdue > 0 ? "warn" : undefined}>
        <dt>Overdue</dt>
        <dd>{overdue}</dd>
      </div>
      <div className="readout" data-tone={running > 0 ? "accent" : undefined}>
        <dt>Running</dt>
        <dd>{running}</dd>
      </div>
    </dl>
  );
}

function Welcome() {
  return (
    <div className="card">
      <Empty
        icon="folder"
        title="Nothing is backed up yet"
        action={
          <div className="row" style={{ justifyContent: "center", marginTop: 8 }}>
            <Link to="/setup" className="btn" data-kind="primary">
              Set up backups
            </Link>
          </div>
        }
      >
        Choose where backups go and which folders to back up. If your other computers already
        use sietch, invite this one from one of them and join with the invite.
      </Empty>
    </div>
  );
}

export function Overview() {
  const devices = useDevices();
  const inbox = useInbox();
  const held = new Map<string, number[]>();
  for (const item of inbox.data?.items ?? []) {
    if (item.kind !== "run_held") continue;
    const key = `${item.device}/${item.plan}`;
    held.set(key, [...(held.get(key) ?? []), item.run]);
  }
  const own = useStatus(null);
  const list = devices.data?.devices.filter((d) => !d.removed_at) ?? [];
  list.sort((a, b) => Number(Boolean(b.this)) - Number(Boolean(a.this)) || a.device.localeCompare(b.device));
  const noPlans = own.data && own.data.plans.length === 0 && list.length <= 1;
  return (
    <>
      <PageHead title="Overview">
        {list.length > 1
          ? `${list.length} computers, and how their backups are doing.`
          : "How this computer's backups are doing."}
      </PageHead>
      <div className="toolbar">
        <a className="btn" href="/files#changes">Changes waiting</a>
        <a className="btn" href="/files#local">Browse files</a>
        <Link className="btn" to="/inbox">Needs attention{inbox.data ? ` · ${inbox.data.items.length}` : ""}</Link>
      </div>
      <div className="stack">
        {own.data && own.data.plans.length > 0 && <Readouts status={own.data} />}
        {(devices.isPending || own.isPending) && (
          <>
            <Skeleton />
            <Skeleton lines={2} />
          </>
        )}
        {devices.isError && (
          <ErrorNotice error={devices.error} retry={() => void devices.refetch()} />
        )}
        {noPlans ? <Welcome /> : list.map((device) => <DeviceCard key={device.device} device={device} held={held} />)}
      </div>
    </>
  );
}
