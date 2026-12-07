// The computers paired with this one: when each was last heard from,
// inviting a new one, and taking a lost one out.

import { useEffect, useRef, useState } from "react";

import type { DeviceView, UnixTime } from "../api.generated";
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
import { absolute, count, relative } from "../format";
import { useAct, useDevices } from "../queries";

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
      </div>
      <InviteDialog open={inviting} onClose={() => setInviting(false)} />
    </>
  );
}
