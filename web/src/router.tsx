// Seven pages and a setup flow don't need a router library: the path is the
// state, and links push to history.

import { useEffect, useState, type AnchorHTMLAttributes, type MouseEvent } from "react";

export const pages = [
  "/",
  "/files",
  "/rules",
  "/queue",
  "/inbox",
  "/devices",
  "/destinations",
  "/secrets",
  "/plugins",
  "/diagnostics",
  "/setup",
] as const;
export type Page = (typeof pages)[number];

function current(): Page {
  const path = window.location.pathname.replace(/\/+$/, "") || "/";
  return (pages as readonly string[]).includes(path) ? (path as Page) : "/";
}

const listeners = new Set<() => void>();

export function navigate(to: Page) {
  if (to !== current()) window.history.pushState(null, "", to);
  for (const listener of listeners) listener();
  window.scrollTo(0, 0);
}

export function usePage(): Page {
  const [page, setPage] = useState(current);
  useEffect(() => {
    const update = () => setPage(current());
    listeners.add(update);
    window.addEventListener("popstate", update);
    return () => {
      listeners.delete(update);
      window.removeEventListener("popstate", update);
    };
  }, []);
  return page;
}

export function Link({
  to,
  ...props
}: { to: Page } & Omit<AnchorHTMLAttributes<HTMLAnchorElement>, "href">) {
  const onClick = (event: MouseEvent<HTMLAnchorElement>) => {
    if (event.metaKey || event.ctrlKey || event.shiftKey || event.button !== 0) return;
    event.preventDefault();
    navigate(to);
  };
  return <a href={to} onClick={onClick} {...props} />;
}
