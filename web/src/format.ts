// How times, sizes and states read to people.

import type { Blocked, JobKind, Next, UnixTime } from "./api.generated";

/** `5 minutes ago`, `in 2 hours`, `just now`. */
export function relative(time: UnixTime, now: UnixTime): string {
  const secs = time - now;
  const span = Math.abs(secs);
  if (span < 45) return "just now";
  const [amount, unit] =
    span < 3600
      ? [Math.round(span / 60), "minute"]
      : span < 2 * 86400
        ? [Math.round(span / 3600), "hour"]
        : [Math.round(span / 86400), "day"];
  const text = `${amount} ${unit}${amount === 1 ? "" : "s"}`;
  return secs > 0 ? `in ${text}` : `${text} ago`;
}

/** The local date and time, for tooltips. */
export function absolute(time: UnixTime): string {
  return new Date(time * 1000).toLocaleString(undefined, {
    dateStyle: "medium",
    timeStyle: "short",
  });
}

export function bytes(n: number): string {
  if (n < 1024) return `${n} B`;
  const units = ["KiB", "MiB", "GiB", "TiB"];
  let value = n / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value >= 100 ? value.toFixed(0) : value.toFixed(1)} ${units[unit]}`;
}

export function count(n: number, noun: string, plural = `${noun}s`): string {
  return `${n.toLocaleString()} ${n === 1 ? noun : plural}`;
}

/** A message as a sentence: what the daemon says carries no full stop. */
export function sentence(text: string): string {
  const trimmed = text.trim();
  return /[.!?]$/.test(trimmed) ? trimmed : `${trimmed}.`;
}

/** The folder every one of `paths` is in. */
export function commonFolder(paths: string[]): string {
  const [first, ...rest] = paths;
  if (first === undefined) return "/";
  let parts = first.split("/").slice(0, -1);
  for (const path of rest) {
    const other = path.split("/");
    let i = 0;
    while (i < parts.length && parts[i] === other[i]) i += 1;
    parts = parts.slice(0, i);
  }
  return parts.join("/") || "/";
}

export function nextRun(next: Next, now: UnixTime): string {
  switch (next.kind) {
    case "manual":
      return "only when started";
    case "now":
      return "as soon as it can";
    case "at":
      return next.at <= now ? "due now" : relative(next.at, now);
  }
}

export function waitingBecause(blocked: Blocked | null | undefined): string {
  if (!blocked) return "Waiting";
  switch (blocked.reason) {
    case "paused":
      return "Waiting: the queue is paused";
    case "limit":
      return "Waiting for other jobs to finish";
    case "destination_busy":
      return `Waiting: another job is using ${blocked.destination}`;
    case "unmet":
      if (blocked.unmet === "disconnected") return "Waiting for a disconnected drive";
      if ("ac_power" in blocked.unmet) {
        return blocked.unmet.ac_power.wanted ? "Waiting for AC power" : "Waiting to be on battery";
      }
      return blocked.unmet.metered.wanted
        ? "Waiting for a metered network"
        : "Waiting for an unmetered network";
    case "behind":
      return "Waiting to read this computer's records";
  }
}

export function jobTitle(kind: JobKind): string {
  switch (kind.kind) {
    case "run":
      return `Back up ${kind.plan}`;
    case "cleanup":
      return `${kind.dry_run ? "Preview cleanup of" : "Clean up"} ${kind.plan}`;
    case "restore":
      return kind.flat ? `Copy from ${kind.device ?? "this computer"}` : "Restore files";
    case "receive":
      return `Receive ${kind.receive}`;
    case "check":
      return `Check ${kind.destination}${kind.read_data ? ", reading everything back" : ""}`;
  }
}
