// The frame around every page: navigation, connection state and theme.

import { useEffect, useState, type ReactNode } from "react";

import { Link, type Page } from "../router";
import type { Live } from "../queries";
import { useTheme, type Theme } from "../theme";
import { Icon, Logo } from "./ui";

type NavItem = { to: Page; label: string; icon: Parameters<typeof Icon>[0]["name"] };

const nav: NavItem[] = [
  { to: "/", label: "Overview", icon: "home" },
  { to: "/files", label: "Files", icon: "folder" },
  { to: "/rules", label: "Rules", icon: "rules" },
  { to: "/queue", label: "Queue", icon: "queue" },
  { to: "/inbox", label: "Inbox", icon: "inbox" },
  { to: "/devices", label: "Devices", icon: "devices" },
  { to: "/destinations", label: "Destinations", icon: "drive" },
  { to: "/secrets", label: "Secrets", icon: "key" },
  { to: "/plugins", label: "Plugins", icon: "code" },
];

/**
 * Where this build's source is. The AGPL (section 13) asks whoever runs a
 * changed sietch for others to offer them its source: point this at yours.
 */
export const SOURCE_URL = "https://github.com/ofweb/sietch";

function SourceLink({ className }: { className: string }) {
  return (
    <a className={className} href={SOURCE_URL} target="_blank" rel="noreferrer">
      <Icon name="code" />
      <span>Source code</span>
    </a>
  );
}

/** What fits in the phone's bottom bar; the rest is under More. */
const PHONE_BAR = 5;

const liveText: Record<Live, string> = {
  connecting: "Connecting…",
  live: "Live",
  offline: "Reconnecting…",
};

function NavLinks({ page, inbox, items }: { page: Page; inbox: number; items: NavItem[] }) {
  return (
    <>
      {items.map((item) => (
        <Link
          key={item.to}
          to={item.to}
          className="nav-link"
          aria-current={page === item.to ? "page" : undefined}
        >
          <Icon name={item.icon} />
          <span>{item.label}</span>
          {item.to === "/inbox" && inbox > 0 && (
            <span className="nav-count" aria-label={`${inbox} to look at`}>
              {inbox}
            </span>
          )}
        </Link>
      ))}
    </>
  );
}

function MoreMenu({ page, items }: { page: Page; items: NavItem[] }) {
  const [open, setOpen] = useState(false);
  const here = items.some((item) => item.to === page) || page === "/diagnostics";
  useEffect(() => setOpen(false), [page]);
  return (
    <div className="more-wrap">
      <button
        type="button"
        className="nav-link"
        aria-expanded={open}
        aria-current={here ? "page" : undefined}
        onClick={() => setOpen(!open)}
      >
        <Icon name="more" />
        <span>More</span>
      </button>
      {open && (
        <div className="more-menu">
          <NavLinks page={page} inbox={0} items={items} />
          <Link
            to="/diagnostics"
            className="nav-link"
            aria-current={page === "/diagnostics" ? "page" : undefined}
          >
            <Icon name="activity" />
            <span>Diagnostics</span>
          </Link>
          <SourceLink className="nav-link" />
        </div>
      )}
    </div>
  );
}

function ThemeSwitch() {
  const [theme, setTheme] = useTheme();
  const options: [Theme, string][] = [
    ["system", "Auto"],
    ["light", "Light"],
    ["dark", "Dark"],
  ];
  return (
    <div className="theme-switch" role="group" aria-label="Theme">
      {options.map(([value, label]) => (
        <button
          key={value}
          type="button"
          aria-pressed={theme === value}
          onClick={() => setTheme(value)}
        >
          {label}
        </button>
      ))}
    </div>
  );
}

export function Layout({
  page,
  device,
  live,
  inbox,
  children,
}: {
  page: Page;
  device?: string;
  live: Live;
  inbox: number;
  children: ReactNode;
}) {
  return (
    <div className="app">
      <nav className="sidebar" aria-label="Main">
        <div className="brand">
          <Logo />
          sietch
        </div>
        <NavLinks page={page} inbox={inbox} items={nav} />
        <div className="sidebar-foot">
          {device && (
            <div className="row" style={{ gap: 6 }}>
              <Icon name="laptop" />
              <span>
                This computer: <strong className="muted">{device}</strong>
              </span>
            </div>
          )}
          <span className="live" data-live={live}>
            {liveText[live]}
          </span>
          <ThemeSwitch />
          <Link
            to="/diagnostics"
            className="source-link"
            aria-current={page === "/diagnostics" ? "page" : undefined}
          >
            <Icon name="activity" />
            <span>Diagnostics</span>
          </Link>
          <SourceLink className="source-link" />
        </div>
      </nav>
      <header className="topbar">
        <div className="brand">
          <Logo />
          sietch
        </div>
        <span className="spacer" />
        {device && <span className="small muted">{device}</span>}
        <span className="live small" data-live={live} aria-label={liveText[live]} />
      </header>
      <main className="main">{children}</main>
      <nav className="bottombar" aria-label="Main">
        <NavLinks page={page} inbox={inbox} items={nav.slice(0, PHONE_BAR)} />
        <MoreMenu page={page} items={nav.slice(PHONE_BAR)} />
      </nav>
    </div>
  );
}

export { ThemeSwitch };
