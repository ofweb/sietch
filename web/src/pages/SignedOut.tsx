import { Logo } from "../components/ui";
import { ThemeSwitch } from "../components/Layout";

export function SignedOut() {
  return (
    <main className="main welcome">
      <div className="brand">
        <Logo />
        sietch
      </div>
      <div className="card">
        <div className="card-body stack">
          <h1>Sign in from this computer</h1>
          <p className="muted" style={{ margin: 0 }}>
            sietch only opens for people at this computer. Run this in a terminal, and it opens
            the page signed in:
          </p>
          <pre className="pre">sietch ui</pre>
          <p className="muted small" style={{ margin: 0 }}>
            The link it opens works once, for a few minutes. This browser then stays signed in.
          </p>
        </div>
      </div>
      <div className="row" style={{ justifyContent: "center", marginTop: 16 }}>
        <ThemeSwitch />
      </div>
    </main>
  );
}
