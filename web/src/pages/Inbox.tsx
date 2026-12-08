// What needs looking at, on every computer. Until alerts arrive, it is
// failing and overdue plans, silent devices, broken config, and receives
// that failed or left files alone.

import type { InboxItem, UnixTime } from "../api.generated";
import { Button, Empty, ErrorNotice, Icon, PageHead, Skeleton } from "../components/ui";
import { absolute, relative } from "../format";
import { useAct, useInbox, useStatus } from "../queries";
import { Link } from "../router";

function since(time: UnixTime | null | undefined, now: UnixTime): string {
  return time ? `Last backed up ${relative(time, now)}.` : "It has never been backed up.";
}

function Item({ item, now, here }: { item: InboxItem; now: UnixTime; here: string }) {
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
  let tone: "bad" | "warn";
  switch (item.kind) {
    case "config_problem":
      tone = "bad";
      title = `${item.device}: the config can't be read`;
      detail = item.problem.message;
      break;
    case "plan_failed":
      tone = "bad";
      title = `${item.plan} on ${item.device} ${item.failures === 1 ? "failed" : `failed ${item.failures} times`}`;
      detail = [item.error?.message, since(item.last_success, now)].filter(Boolean).join(" ");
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
  const status = useStatus(null);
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
                  here={status.data?.device ?? ""}
                />
              ))}
            </ul>
          </section>
        )}
      </div>
    </>
  );
}
