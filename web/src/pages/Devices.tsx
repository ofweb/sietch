// The computers paired with this one: when each was last heard from,
// inviting a new one, and taking a lost one out; and what this computer
// receives from them.

import { useEffect, useRef, useState } from "react";

import type { DeviceView, ReceiveView, UnixTime } from "../api.generated";
import {
  Button,
  Chip,
  Confirm,
  Empty,
  ErrorNotice,
  Field,
  Icon,
  PageHead,
  Skeleton,
} from "../components/ui";
import { absolute, bytes, count, relative } from "../format";
import { useAct, useConfig, useDevices, useReceives } from "../queries";
import { Link } from "../router";

/** `path` with this computer's home as `~`. */
function tilde(path: string, home: string): string {
  if (home && (path === home || path.startsWith(`${home}/`))) return `~${path.slice(home.length)}`;
  return path;
}

function ReceiveRow({
  receive,
  now,
  home,
}: {
  receive: ReceiveView;
  now: UnixTime;
  home: string;
}) {
  const act = useAct();
  const [stopping, setStopping] = useState(false);
  const [keep, setKeep] = useState(false);
  const last = receive.last;
  const attention = (last?.in_the_way?.length ?? 0) + (last?.failed?.length ?? 0);
  return (
    <li data-testid={`receive-${receive.name}`}>
      <Icon name="download" />
      <div className="item-main">
        <div className="row">
          <span className="item-title">{receive.name}</span>
          {!receive.enabled && <Chip>Off</Chip>}
          {receive.error && <Chip tone="bad">Failed</Chip>}
          {!receive.error && attention > 0 && (
            <Chip tone="warn">{count(attention, "file")} to look at</Chip>
          )}
        </div>
        <div className="item-sub">
          <span className="mono" style={{ overflowWrap: "anywhere" }}>
            {receive.from}:{receive.folder}
          </span>{" "}
          →{" "}
          <span className="mono" style={{ overflowWrap: "anywhere" }}>
            {tilde(receive.into, home)}
          </span>
        </div>
        <div className="item-sub">
          {count(receive.copies, "copy", "copies")} · {bytes(receive.bytes)}
          {receive.last_at ? (
            <span title={absolute(receive.last_at)}>
              {" "}
              · {receive.error ? "tried" : "brought up to date"} {relative(receive.last_at, now)}
            </span>
          ) : (
            " · not fetched yet"
          )}
        </div>
        {receive.error && (
          <div className="item-sub" style={{ color: "var(--bad)" }}>
            {receive.error.message}
          </div>
        )}
      </div>
      <div className="row" style={{ gap: 6 }}>
        <Button
          size="small"
          busy={act.isPending && !stopping}
          onClick={() =>
            act.mutate({
              request: "enqueue",
              job: { kind: "receive", receive: receive.name },
              wait: false,
            })
          }
        >
          <Icon name="retry" />
          Update now
        </Button>
        <Button kind="danger" size="small" onClick={() => setStopping(true)}>
          Stop receiving
        </Button>
      </div>
      <Confirm
        open={stopping}
        title={`Stop receiving ${receive.name}?`}
        confirm={keep ? "Stop, keep the copies" : "Stop and delete the copies"}
        danger={!keep}
        busy={act.isPending}
        onCancel={() => setStopping(false)}
        onConfirm={() =>
          act.mutate(
            { request: "receive_remove", name: receive.name, keep },
            { onSettled: () => setStopping(false) },
          )
        }
      >
        <p>
          {receive.from}&rsquo;s files stay backed up where they are. The{" "}
          {count(receive.copies, "copy", "copies")} in{" "}
          <span className="mono">{tilde(receive.into, home)}</span>:
        </p>
        <div className="choices">
          <label className="choice">
            <input type="radio" name="stop-receive" checked={!keep} onChange={() => setKeep(false)} />
            <span>
              <strong>Delete them</strong>
              <br />
              <span className="small muted">
                Files of this computer&rsquo;s own in that folder stay.
              </span>
            </span>
          </label>
          <label className="choice">
            <input type="radio" name="stop-receive" checked={keep} onChange={() => setKeep(true)} />
            <span>
              <strong>Keep them</strong>
              <br />
              <span className="small muted">
                As ordinary files of this computer&rsquo;s, which it backs up.
              </span>
            </span>
          </label>
        </div>
      </Confirm>
    </li>
  );
}

/** What this computer keeps copies of, from the others. */
function Received({ others }: { others: number }) {
  const receives = useReceives();
  const config = useConfig();
  const home = config.data?.home ?? "";
  const list = receives.data?.receives ?? [];
  return (
    <section className="card" aria-label="Received here">
      <div className="card-head">
        <Icon name="download" />
        <h2>Received here</h2>
      </div>
      {receives.isPending ? (
        <div className="card-body">
          <Skeleton lines={2} />
        </div>
      ) : receives.isError ? (
        <div className="card-body">
          <ErrorNotice error={receives.error} retry={() => void receives.refetch()} />
        </div>
      ) : list.length === 0 ? (
        <Empty icon="download" title="Nothing received yet">
          {others > 0 ? (
            <>
              Keep copies of another computer&rsquo;s folder here, up to date with its backups
              even while it&rsquo;s off: in <Link to="/files">Files</Link>, pick its folder and
              choose Copy to this computer.
            </>
          ) : (
            "Once another computer has joined, its folders can be copied here and kept up to date."
          )}
        </Empty>
      ) : (
        <ul className="list">
          {list.map((receive) => (
            <ReceiveRow
              key={receive.name}
              receive={receive}
              now={receives.data.now}
              home={home}
            />
          ))}
        </ul>
      )}
    </section>
  );
}

function InviteDialog({ open, onClose }: { open: boolean; onClose: () => void }) {
  const act = useAct();
  const [name, setName] = useState("");
  const dialog = useRef<HTMLDialogElement>(null);
  const invite = act.data?.response === "invited" ? act.data : undefined;
  useEffect(() => {
    const el = dialog.current;
    if (open && el && !el.open) el.showModal();
    if (!open && el?.open) el.close();
  }, [open]);
  const close = () => {
    act.reset();
    setName("");
    onClose();
  };
  const download = () => {
    if (!invite) return;
    const url = URL.createObjectURL(new Blob([invite.invite], { type: "application/toml" }));
    const a = document.createElement("a");
    a.href = url;
    a.download = `sietch-invite-${invite.device}.toml`;
    a.click();
    URL.revokeObjectURL(url);
  };
  return (
    <dialog
      ref={dialog}
      onCancel={close}
      aria-labelledby="invite-title"
    >
      <div className="dialog-body form">
        <h2 id="invite-title">Invite a computer</h2>
        {!invite ? (
          <>
            <p style={{ margin: 0 }}>
              The new computer gets its own backups in your destinations, and can read this
              one's. Give it a short name; it can't be changed later.
            </p>
            <Field label="Its name" hint="Letters, digits, - and _: desk, mums-laptop.">
              {(id) => (
                <input
                  id={id}
                  value={name}
                  autoFocus
                  onChange={(e) => setName(e.target.value)}
                  placeholder="desk"
                />
              )}
            </Field>
            {act.isError && <ErrorNotice error={act.error} />}
          </>
        ) : (
          <>
            <p style={{ margin: 0 }}>
              Take this invite to <strong>{invite.device}</strong> and paste it into its sietch
              (Set up → Join), or save it and run <code>sietch join</code> there. Keep it
              private: it lets a computer join.
            </p>
            <pre className="pre" aria-label="Invite">
              {invite.invite}
            </pre>
            <div className="row">
              <Button onClick={() => void navigator.clipboard?.writeText(invite.invite)}>
                Copy
              </Button>
              <Button onClick={download}>Save as file</Button>
            </div>
          </>
        )}
      </div>
      <div className="dialog-actions">
        {!invite ? (
          <>
            <Button onClick={close}>Cancel</Button>
            <Button
              kind="primary"
              busy={act.isPending}
              disabled={!name.trim()}
              onClick={() => act.mutate({ request: "invite", device: name.trim() })}
            >
              Make invite
            </Button>
          </>
        ) : (
          <Button kind="primary" onClick={close}>
            Done
          </Button>
        )}
      </div>
    </dialog>
  );
}

function DeviceRow({ device, now }: { device: DeviceView; now: UnixTime }) {
  const act = useAct();
  const [asking, setAsking] = useState(false);
  const removed = device.removed_at !== undefined && device.removed_at !== null;
  return (
    <li data-testid={`device-${device.device}`}>
      <Icon name="laptop" />
      <div className="item-main">
        <div className="row">
          <span className="item-title">{device.device}</span>
          {device.this && <Chip tone="accent">This computer</Chip>}
          {device.stale && !removed && <Chip tone="warn">Not heard from for a while</Chip>}
          {removed && <Chip tone="bad">Removed</Chip>}
          {device.failing > 0 && !removed && (
            <Chip tone="bad">{count(device.failing, "failing plan")}</Chip>
          )}
          {device.stale_plans > 0 && !removed && (
            <Chip tone="warn">{count(device.stale_plans, "overdue plan")}</Chip>
          )}
        </div>
        <div className="item-sub">
          {count(device.plans, "plan")}
          {device.seen_at && (
            <span title={absolute(device.seen_at)}> · seen {relative(device.seen_at, now)}</span>
          )}
          {device.via && !device.this && <> · paired through {device.via}</>}
          {device.sietch_version && <> · sietch {device.sietch_version}</>}
          {removed && (device.removed_by?.length ?? 0) > 0 && (
            <> · removed by {device.removed_by?.join(", ")}</>
          )}
        </div>
      </div>
      {!device.this && !removed && (
        <>
          <Button kind="danger" size="small" onClick={() => setAsking(true)}>
            Remove
          </Button>
          <Confirm
            open={asking}
            title={`Remove ${device.device}?`}
            confirm={`Remove ${device.device}`}
            danger
            busy={act.isPending}
            onCancel={() => setAsking(false)}
            onConfirm={() =>
              act.mutate(
                { request: "device_remove", device: device.device },
                { onSettled: () => setAsking(false) },
              )
            }
          >
            <p>
              For a lost or stolen computer. What it writes from now on doesn't count, and every
              computer takes back the keys it gave it to read their backups. Its own backups
              stay, readable from here.
            </p>
          </Confirm>
        </>
      )}
    </li>
  );
}

export function Devices() {
  const devices = useDevices();
  const [inviting, setInviting] = useState(false);
  const list = devices.data?.devices ?? [];
  const sorted = [...list].sort(
    (a, b) =>
      Number(Boolean(b.this)) - Number(Boolean(a.this)) ||
      Number(Boolean(a.removed_at)) - Number(Boolean(b.removed_at)) ||
      a.device.localeCompare(b.device),
  );
  return (
    <>
      <PageHead
        title="Devices"
        actions={
          <Button kind="primary" onClick={() => setInviting(true)}>
            <Icon name="plus" />
            Invite a computer
          </Button>
        }
      >
        Each computer backs up to its own repositories, and can read the others'.
      </PageHead>
      <div className="stack">
        {devices.isPending && <Skeleton lines={2} />}
        {devices.isError && (
          <ErrorNotice error={devices.error} retry={() => void devices.refetch()} />
        )}
        {devices.data && list.length <= 1 && (devices.data.invited ?? []).length === 0 && (
          <div className="card">
            <Empty
              icon="devices"
              title="Only this computer so far"
              action={
                <Button kind="primary" onClick={() => setInviting(true)}>
                  Invite a computer
                </Button>
              }
            >
              Invite your other computers, and each can see how the others' backups are doing
              and get their files back, even while they're off.
            </Empty>
          </div>
        )}
        {devices.data && (list.length > 1 || (devices.data.invited ?? []).length > 0) && (
          <section className="card" aria-label="Devices">
            <ul className="list">
              {sorted.map((device) => (
                <DeviceRow key={device.device} device={device} now={devices.data.now} />
              ))}
              {(devices.data.invited ?? []).map((device) => (
                <li key={device} data-testid={`invited-${device}`}>
                  <Icon name="clock" />
                  <div className="item-main">
                    <span className="item-title">{device}</span>
                    <div className="item-sub">Invited; it hasn't joined yet.</div>
                  </div>
                  <Chip>Invited</Chip>
                </li>
              ))}
            </ul>
          </section>
        )}
        {devices.data && <Received others={list.filter((d) => !d.this && !d.removed_at).length} />}
      </div>
      <InviteDialog open={inviting} onClose={() => setInviting(false)} />
    </>
  );
}
