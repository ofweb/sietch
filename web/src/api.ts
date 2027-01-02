// Talking to the daemon: one request route, the same envelope as the CLI's
// socket, and the final reply. Types come from `api.generated.ts`.

import type { Envelope, Failure, Reply, Request, Response } from "./api.generated";

export type { Failure };

/** The protocol version this build speaks; the daemon refuses others. */
export const PROTOCOL = 1;

type Name = Response["response"];
export type Answer<K extends Name> = Extract<Response, { response: K }>;

/** Why a request failed: the daemon's own failure, or that it was unreachable. */
export class ApiError extends Error {
  readonly failure: Failure;
  /** The browser isn't signed in: `sietch ui` fixes it. */
  readonly signedOut: boolean;
  /** The daemon didn't answer at all. */
  readonly unreachable: boolean;

  constructor(failure: Failure, opts: { signedOut?: boolean; unreachable?: boolean } = {}) {
    super(failure.message);
    this.failure = failure;
    this.signedOut = opts.signedOut ?? false;
    this.unreachable = opts.unreachable ?? false;
  }
}

/** Sends `request` and returns the answer, which must be of kind `expect`. */
export async function ask<K extends Name>(request: Request, expect: K, signal?: AbortSignal): Promise<Answer<K>> {
  const envelope: Envelope = { protocol: PROTOCOL, request };
  let res: globalThis.Response;
  try {
    res = await fetch("/api/request", {
      method: "POST",
      signal,
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(envelope),
      credentials: "same-origin",
    });
  } catch {
    throw new ApiError(
      { message: "Can't reach the sietch daemon on this computer." },
      { unreachable: true },
    );
  }
  let reply: Reply;
  try {
    reply = (await res.json()) as Reply;
  } catch {
    throw new ApiError(
      { message: `The daemon answered with HTTP ${res.status}.` },
      { unreachable: res.status >= 500 },
    );
  }
  if ("error" in reply) {
    throw new ApiError(reply.error, { signedOut: res.status === 401 });
  }
  if (!("done" in reply) || reply.done.response !== expect) {
    throw new ApiError({ message: "The daemon answered something unexpected." });
  }
  return reply.done as Answer<K>;
}

/** The message and its causes, on one line. */
export function oneLine(failure: Failure): string {
  return [failure.message, ...(failure.causes ?? [])].join(": ");
}
