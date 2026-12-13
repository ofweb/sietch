// The few building blocks every page uses.

import {
  useEffect,
  useId,
  useRef,
  useState,
  type ButtonHTMLAttributes,
  type ReactNode,
} from "react";

import { ApiError, oneLine } from "../api";

type IconName =
  | "home"
  | "queue"
  | "inbox"
  | "devices"
  | "drive"
  | "up"
  | "down"
  | "x"
  | "retry"
  | "play"
  | "pause"
  | "alert"
  | "info"
  | "check"
  | "plus"
  | "clock"
  | "laptop"
  | "folder"
  | "file"
  | "download"
  | "rules"
  | "more"
  | "right"
  | "cloud"
  | "code"
  | "activity"
  | "copy"
  | "key";

const paths: Record<IconName, ReactNode> = {
  home: <path d="M3 10.5 12 3l9 7.5V20a1 1 0 0 1-1 1h-5v-6h-6v6H4a1 1 0 0 1-1-1z" />,
  queue: (
    <>
      <path d="M4 6h16M4 12h16M4 18h10" />
    </>
  ),
  inbox: (
    <>
      <path d="M3 13h5l2 3h4l2-3h5" />
      <path d="M5 5h14l2 8v6a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1v-6z" />
    </>
  ),
  devices: (
    <>
      <rect x="3" y="4" width="13" height="10" rx="1.5" />
      <path d="M1.5 17h16" />
      <rect x="18" y="8" width="4.5" height="10" rx="1" />
    </>
  ),
  drive: (
    <>
      <rect x="3" y="5" width="18" height="6" rx="1.5" />
      <rect x="3" y="13" width="18" height="6" rx="1.5" />
      <path d="M7 8h.01M7 16h.01" />
    </>
  ),
  up: <path d="m6 15 6-6 6 6" />,
  down: <path d="m6 9 6 6 6-6" />,
  x: <path d="M6 6l12 12M18 6 6 18" />,
  retry: (
    <>
      <path d="M4 12a8 8 0 0 1 14-5.3L20 9" />
      <path d="M20 4v5h-5" />
      <path d="M20 12a8 8 0 0 1-14 5.3L4 15" />
      <path d="M4 20v-5h5" />
    </>
  ),
  play: <path d="M7 5v14l12-7z" />,
  pause: <path d="M8 5v14M16 5v14" />,
  alert: (
    <>
      <path d="M12 3 2 20h20z" />
      <path d="M12 10v4M12 17h.01" />
    </>
  ),
  info: (
    <>
      <circle cx="12" cy="12" r="9" />
      <path d="M12 11v6M12 7.5h.01" />
    </>
  ),
  check: <path d="m5 12.5 4.5 4.5L19 7" />,
  plus: <path d="M12 5v14M5 12h14" />,
  clock: (
    <>
      <circle cx="12" cy="12" r="9" />
      <path d="M12 7v5l3 2" />
    </>
  ),
  laptop: (
    <>
      <rect x="4" y="5" width="16" height="11" rx="1.5" />
      <path d="M2 19h20" />
    </>
  ),
  folder: <path d="M3 6a1 1 0 0 1 1-1h5l2 2h9a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1z" />,
  cloud: <path d="M7 18a5 5 0 1 1 .9-9.9A6 6 0 0 1 19 10a4 4 0 0 1-1 8z" />,
  file: (
    <>
      <path d="M6 3h8l4 4v13a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1z" />
      <path d="M14 3v4h4" />
    </>
  ),
  download: (
    <>
      <path d="M12 4v11M7 10l5 5 5-5" />
      <path d="M5 20h14" />
    </>
  ),
  right: <path d="m9 6 6 6-6 6" />,
  rules: <path d="M4 5h16l-6 7.5V18l-4 2v-7.5z" />,
  more: <path d="M5 12h.01M12 12h.01M19 12h.01" strokeWidth="3" />,
  code: <path d="m8 7-5 5 5 5M16 7l5 5-5 5M13.5 5l-3 14" />,
  activity: <path d="M3 12h4l3-7 4 14 3-7h4" />,
  copy: (
    <>
      <rect x="9" y="9" width="11" height="11" rx="1.5" />
      <path d="M5 15H4a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1h10a1 1 0 0 1 1 1v1" />
    </>
  ),
  key: (
    <>
      <circle cx="8" cy="15" r="4" />
      <path d="m11 12 9-9M17 6l3 3M14 9l3 3" />
    </>
  ),
};

export function Icon({ name, label }: { name: IconName; label?: string }) {
  return (
    <svg
      className="icon"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="square"
      strokeLinejoin="miter"
      aria-hidden={label ? undefined : true}
      aria-label={label}
      role={label ? "img" : undefined}
    >
      {paths[name]}
    </svg>
  );
}

/** The Barchan S: two dunes on a cut-corner tile. Kept in step with docs/logo/. */
export function Logo() {
  return (
    <svg viewBox="0 0 32 32" aria-hidden="true">
      <path d="M7 0H32V25L25 32H0V7Z" fill="var(--accent)" />
      <path
        d="M24.28 8.18C19.22 5.24 9.74 5.88 8.09 10.66C6.8 14.16 10.11 15.17 16 14.62C19.5 14.25 22.26 14.71 24.1 15.82C21.15 12.41 16.46 12.04 13.24 11.58C11.03 11.22 11.4 9.38 14.9 9.01C18.76 8.55 21.89 9.01 24.28 8.18Z"
        fill="var(--surface)"
      />
      <path
        d="M7.72 23.82C12.78 26.76 22.26 26.12 23.91 21.34C25.2 17.84 21.89 16.83 16 17.38C12.5 17.75 9.74 17.29 7.9 16.18C10.85 19.59 15.54 19.96 18.76 20.42C20.97 20.78 20.6 22.62 17.1 22.99C13.24 23.45 10.11 22.99 7.72 23.82Z"
        fill="var(--surface)"
      />
    </svg>
  );
}

type Kind = "primary" | "danger" | "danger-solid" | "ghost";

export function Button({
  kind,
  size,
  busy,
  children,
  ...props
}: ButtonHTMLAttributes<HTMLButtonElement> & {
  kind?: Kind;
  size?: "small";
  busy?: boolean;
}) {
  return (
    <button
      type="button"
      className="btn"
      data-kind={kind}
      data-size={size}
      aria-busy={busy || undefined}
      {...props}
      disabled={props.disabled || busy}
    >
      {children}
    </button>
  );
}

export function IconButton({
  icon,
  label,
  ...props
}: ButtonHTMLAttributes<HTMLButtonElement> & { icon: IconName; label: string }) {
  return (
    <button type="button" className="icon-btn" aria-label={label} title={label} {...props}>
      <Icon name={icon} />
    </button>
  );
}

export type Tone = "ok" | "warn" | "bad" | "info" | "accent";

export function Chip({ tone, children }: { tone?: Tone; children: ReactNode }) {
  return (
    <span className="chip" data-tone={tone}>
      {children}
    </span>
  );
}

export function Notice({
  tone,
  title,
  children,
  action,
}: {
  tone?: "bad" | "warn";
  title: ReactNode;
  children?: ReactNode;
  action?: ReactNode;
}) {
  return (
    <div className="notice" data-tone={tone} role={tone === "bad" ? "alert" : "status"}>
      <Icon name={tone ? "alert" : "info"} />
      <div className="item-main">
        <strong>{title}</strong>
        {children && <p>{children}</p>}
      </div>
      {action}
    </div>
  );
}

/** A failed request, said plainly, with a way to try again. */
export function ErrorNotice({ error, retry }: { error: unknown; retry?: () => void }) {
  const failure =
    error instanceof ApiError ? error.failure : { message: String(error), causes: [] };
  const unreachable = error instanceof ApiError && error.unreachable;
  return (
    <Notice
      tone="bad"
      title={unreachable ? "Can't reach sietch" : failure.message}
      action={
        retry && (
          <Button size="small" onClick={retry}>
            Try again
          </Button>
        )
      }
    >
      {unreachable
        ? "The sietch daemon on this computer isn't answering. It may be restarting; start it with `systemctl --user start sietch` if it stays away."
        : failure.causes?.length
          ? oneLine({ message: "", causes: failure.causes }).replace(/^: /, "")
          : undefined}
    </Notice>
  );
}

export function Empty({
  icon,
  title,
  children,
  action,
}: {
  icon: IconName;
  title: string;
  children?: ReactNode;
  action?: ReactNode;
}) {
  return (
    <div className="empty">
      <Icon name={icon} />
      <h2>{title}</h2>
      {children && <p>{children}</p>}
      {action}
    </div>
  );
}

/** Four blocks, the lit one stepping round: something is busy. */
export function Chase() {
  return (
    <span className="chase" aria-hidden="true">
      <i />
      <i />
      <i />
      <i />
    </span>
  );
}

/** Work with no known total: the busy blocks and a sweeping bar. */
export function Transfer({ label }: { label: string }) {
  return (
    <div className="transfer">
      <Chase />
      <div className="progress" aria-label={label}>
        <span />
      </div>
    </div>
  );
}

export function Skeleton({ lines = 3 }: { lines?: number }) {
  return (
    <div className="card" aria-busy="true" aria-label="Loading">
      <div className="card-head">
        <div className="skeleton" style={{ width: 160, height: 18 }} />
        <span className="spacer" />
        <Chase />
      </div>
      <div className="card-body stack" style={{ gap: 12 }}>
        {Array.from({ length: lines }, (_, i) => (
          <div key={i} className="skeleton" style={{ width: `${85 - i * 15}%`, height: 14 }} />
        ))}
      </div>
    </div>
  );
}

export function PageHead({
  title,
  children,
  actions,
}: {
  title: string;
  children?: ReactNode;
  actions?: ReactNode;
}) {
  return (
    <header className="page-head">
      <div>
        <h1>{title}</h1>
        {children && <p>{children}</p>}
      </div>
      {actions && <div className="row">{actions}</div>}
    </header>
  );
}

/** A button that opens a menu; Escape or a click elsewhere closes it. */
export function Menu({
  label,
  button,
  children,
}: {
  label: string;
  button: ReactNode;
  children: (close: () => void) => ReactNode;
}) {
  const [open, setOpen] = useState(false);
  const wrap = useRef<HTMLDivElement>(null);
  const id = useId();
  useEffect(() => {
    if (!open) return;
    const onDown = (event: MouseEvent) => {
      if (!wrap.current?.contains(event.target as Node)) setOpen(false);
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") setOpen(false);
    };
    document.addEventListener("mousedown", onDown);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDown);
      document.removeEventListener("keydown", onKey);
    };
  }, [open]);
  return (
    <div className="menu-wrap" ref={wrap}>
      <button
        type="button"
        className="btn position"
        data-size="small"
        aria-haspopup="menu"
        aria-expanded={open}
        aria-controls={id}
        aria-label={label}
        onClick={() => setOpen(!open)}
      >
        {button}
      </button>
      {open && (
        <div className="menu" role="menu" id={id} aria-label={label}>
          {children(() => setOpen(false))}
        </div>
      )}
    </div>
  );
}

/** A modal dialog; Escape closes it. */
export function Dialog({
  open,
  title,
  onClose,
  children,
  actions,
  wide,
}: {
  open: boolean;
  title: string;
  onClose: () => void;
  children: ReactNode;
  actions?: ReactNode;
  wide?: boolean;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    if (open && !el.open) el.showModal();
    if (!open && el.open) el.close();
  }, [open]);
  const id = `${title.replace(/\W+/g, "-")}-title`;
  return (
    <dialog ref={ref} onCancel={onClose} aria-labelledby={id} data-wide={wide || undefined}>
      <div className="dialog-body stack" style={{ gap: 14 }}>
        <h2 id={id} style={{ margin: 0 }}>
          {title}
        </h2>
        {children}
      </div>
      <div className="dialog-actions">
        {actions ?? <Button onClick={onClose}>Close</Button>}
      </div>
    </dialog>
  );
}

/** Asks before something that can't be undone. */
export function Confirm({
  open,
  title,
  children,
  confirm,
  danger,
  busy,
  onConfirm,
  onCancel,
}: {
  open: boolean;
  title: string;
  children: ReactNode;
  confirm: string;
  danger?: boolean;
  busy?: boolean;
  onConfirm: () => void;
  onCancel: () => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const titleId = useId();
  useEffect(() => {
    const el = dialog.current;
    if (!el) return;
    if (open && !el.open) el.showModal();
    if (!open && el.open) el.close();
  }, [open]);
  return (
    <dialog ref={dialog} onCancel={onCancel} aria-labelledby={titleId}>
      <div className="dialog-body">
        <h2 id={titleId}>{title}</h2>
        {children}
      </div>
      <div className="dialog-actions">
        <Button onClick={onCancel}>Cancel</Button>
        <Button kind={danger ? "danger-solid" : "primary"} busy={busy} onClick={onConfirm}>
          {confirm}
        </Button>
      </div>
    </dialog>
  );
}

export function Field({
  label,
  hint,
  children,
}: {
  label: string;
  hint?: ReactNode;
  children: (id: string) => ReactNode;
}) {
  const id = useId();
  return (
    <div className="field">
      <label htmlFor={id}>{label}</label>
      {children(id)}
      {hint && <span className="hint">{hint}</span>}
    </div>
  );
}
