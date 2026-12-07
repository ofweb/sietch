// The frame around every page: navigation, connection state and theme.

import type { ReactNode } from "react";

import { Link, type Page } from "../router";
import type { Live } from "../queries";
import { useTheme, type Theme } from "../theme";
import { Icon, Logo } from "./ui";

const nav: { to: Page; label: string; icon: Parameters<typeof Icon>[0]["name"] }[] = [
  { to: "/", label: "Overview", icon: "home" },
  { to: "/files", label: "Files", icon: "folder" },
  { to: "/queue", label: "Queue", icon: "queue" },
  { to: "/inbox", label: "Inbox", icon: "inbox" },
  { to: "/devices", label: "Devices", icon: "devices" },
  { to: "/destinations", label: "Destinations", icon: "drive" },
];

const liveText: Record<Live, string> = {
  connecting: "Connecting…",
  live: "Live",
  offline: "Reconnecting…",
};

function NavLinks({ page, inbox }: { page: Page; inbox: number }) {
  return (
    <>
      {nav.map((item) => (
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
        <NavLinks page={page} inbox={inbox} />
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
        <NavLinks page={page} inbox={inbox} />
      </nav>
    </div>
  );
}

export { ThemeSwitch };
