import { useState, useEffect } from "react";
import { createRoot } from "react-dom/client";
import { Dashboard } from "./components/Dashboard";
import { ConnectionPanel } from "./components/ConnectionPanel";
import { BackupPanel } from "./components/BackupPanel";
import { useWebBridge, type Snapshot } from "./hooks/useWebBridge";
import type { BridgeStatus } from "./types";
import logo from "./assets/logo.png";
import "./index.css";
import "./App.css";
import "./web.css";

type Bridge = ReturnType<typeof useWebBridge>;
const tabs = ["Live", "Connect", "Settings", "Backup"] as const;
const phases = {
  setup: "Set up account",
  stopped: "Stopped",
  starting: "Signing in",
  totp: "Code required",
  connected: "Connected",
  interrupted: "Reconnecting",
  reauth: "Sign in again",
  stopping: "Stopping",
  invalid: "Check storage",
};

function Admin({ action, message }: Pick<Bridge, "action" | "message">) {
  const [busy, setBusy] = useState(false);
  return (
    <main className="signin admin">
      <form
        className="signin-form"
        onSubmit={async (e) => {
          e.preventDefault();
          const form = e.currentTarget;
          const password = new FormData(form).get("admin");
          form.reset();
          setBusy(true);
          await action("login", { password });
          setBusy(false);
        }}
      >
        <div className="signin-head">
          <img src={logo} width={60} alt="" />
          <h1>TutaBridge</h1>
          <p>Sign in to manage your bridge.</p>
        </div>
        <div className="field">
          <label htmlFor="admin">Administration password</label>
          <input
            required
            id="admin"
            name="admin"
            type="password"
            autoComplete="current-password"
          />
        </div>
        {message && (
          <p className="error-text" role="alert">
            {message}
          </p>
        )}
        <button className="primary big" disabled={busy}>
          {busy ? "Checking…" : "Sign in"}
        </button>
        <p className="signin-note">
          Use the password from your installation. Your Tuta account comes next.
        </p>
      </form>
    </main>
  );
}

function Connect({
  s,
  status,
  action,
}: {
  s: Snapshot;
  status: BridgeStatus;
  action: Bridge["action"];
}) {
  const [secret, setSecret] = useState<string | null>(null);
  const [rotated, setRotated] = useState(false);
  useEffect(() => {
    const hide = () => setSecret(null);
    const timer = setTimeout(hide, 30000);
    window.addEventListener("blur", hide);
    document.addEventListener("visibilitychange", hide);
    return () => {
      clearTimeout(timer);
      window.removeEventListener("blur", hide);
      document.removeEventListener("visibilitychange", hide);
    };
  }, [secret]);
  return (
    <section>
      <ConnectionPanel
        config={s}
        status={status}
        bridgePassword={secret}
        bridgePasswordError={null}
        web={{
          host: s.host,
          available: s.can_reveal,
          hide: () => setSecret(null),
          reveal: async () => {
            const reply = await action("reveal");
            if (reply) setSecret(reply.password);
          },
        }}
        onRegeneratePassword={async () => {
          if (
            confirm(
              "Replace the bridge password? All mail apps will need the new password.",
            )
          ) {
            setSecret(null);
            setRotated(!!(await action("rotate", { confirm: true })));
          }
          return null;
        }}
      />
      <p className="trust">
        <a href="/api/certificate" download>
          Download the mail CA
        </a>{" "}
        · Install only from this trusted HTTPS page.
      </p>
      {rotated && (
        <p className="notice" role="status">
          Password replaced. Choose Show and update both mail servers.
        </p>
      )}
    </section>
  );
}

function Settings({
  s,
  action,
  locked,
}: {
  s: Snapshot;
  action: Bridge["action"];
  locked: boolean;
}) {
  const [saved, setSaved] = useState(false);
  return (
    <section className="web-grid">
      <form
        className="settings-card"
        onChange={() => setSaved(false)}
        onSubmit={async (e) => {
          e.preventDefault();
          const f = new FormData(e.currentTarget);
          setSaved(
            !!(await action("settings", {
              sync_limit: Number(f.get("limit")),
              strict: f.has("strict"),
            })),
          );
        }}
      >
        <h2>Mailbox sync</h2>
        <div className="field">
          <label htmlFor="limit">Messages to preload per folder</label>
          <input
            key={s.sync_limit}
            type="number"
            name="limit"
            id="limit"
            min={0}
            max={100000}
            required
            disabled={locked}
            defaultValue={s.sync_limit}
          />
        </div>
        <p className="muted">
          Older messages load on demand. Set 0 to preload everything.
        </p>
        <label className="check">
          <input
            key={String(s.strict)}
            type="checkbox"
            name="strict"
            disabled={locked}
            defaultChecked={s.strict}
          />{" "}
          Require a matching conversation for replies
        </label>
        <p className="muted">
          Strict threading blocks a reply if Tuta cannot locate the original
          conversation.
        </p>
        <button className="primary" disabled={locked}>
          Save settings
        </button>
        <p className="muted" role="status">
          {locked
            ? "Stop the bridge to make changes."
            : saved
              ? "Saved. Changes apply at the next start."
              : ""}
        </p>
      </form>
      <div className="settings-card">
        <h2>Server</h2>
        <p className="muted">Tuta account</p>
        <strong>{s.email || "Not set up"}</strong>
        <p className="muted">TutaBridge Web</p>
        <code>{s.version}</code>
        <p className="muted">
          Update through your app store or replace the container using the same
          volume.
        </p>
        <button
          onClick={async () => {
            if (await action("renew"))
              alert("Session extended, up to 8 hours from sign-in.");
          }}
        >
          Extend admin session
        </button>
        <p className="muted">
          Sign out after 30 minutes without an action. Mail delivery continues.
        </p>
      </div>
    </section>
  );
}

function Console({ b, s }: { b: Bridge; s: Snapshot }) {
  const [tab, setTab] = useState<(typeof tabs)[number]>("Live");
  const { action } = b;
  const running = ["connected", "interrupted"].includes(s.phase);
  const starting = !!s.attempt || s.phase === "stopping";
  const status: BridgeStatus = running
    ? "Running"
    : starting
      ? "Starting"
      : s.error
        ? { Error: s.error }
        : "Stopped";
  const backup = s.backup;
  return (
    <div className="app">
      <header className="app-header">
        <div className="header-left">
          <img src={logo} alt="" className="app-logo" width={28} />
          <h1>TutaBridge</h1>
        </div>
        <nav className="tabs" aria-label="Sections">
          {tabs.map((name) => (
            <button
              key={name}
              className={tab === name ? "active" : ""}
              aria-pressed={tab === name}
              onClick={() => setTab(name)}
            >
              {name}
            </button>
          ))}
        </nav>
        <div className="header-right">
          <span className="header-status">
            <span className={"status-dot dot-" + s.phase} />
            {phases[s.phase]}
          </span>
          {running && (
            <button
              className="ghost small"
              disabled={backup.busy}
              onClick={() => void action("stop")}
            >
              Stop
            </button>
          )}
          {s.attempt?.owned && (
            <button
              className="ghost small"
              onClick={() => void action("answer", { id: s.attempt?.id })}
            >
              Cancel
            </button>
          )}
          <button className="ghost small" onClick={() => void action("logout")}>
            Sign out
          </button>
        </div>
      </header>
      {s.test && <div className="sample">Test data · Synthetic mailbox</div>}
      {(b.message || b.offline) && (
        <div className="error-text" role="alert">
          {b.offline ? "Web connection interrupted. Reconnecting…" : b.message}
        </div>
      )}
      {s.attempt && (
        <div className="notice">
          {s.attempt.owned
            ? "Sign-in expires at " +
              new Date(s.attempt.expires * 1000).toLocaleTimeString()
            : "A sign-in is in progress in another session."}
        </div>
      )}
      {s.phase === "interrupted" && (
        <div className="notice">
          Waiting for Tuta. To reconnect manually, stop and start the bridge.
        </div>
      )}
      <main className="app-content">
        {s.phase === "invalid" ? (
          <p className="error-text">{s.error}</p>
        ) : (
          <>
            {tab === "Live" && (
              <Dashboard
                key={s.attempt?.id ?? "idle"}
                config={s}
                stats={s.stats}
                status={status}
                logs={[]}
                needsTotp={s.phase === "totp"}
                hasSavedSession={s.saved}
                sessionWarning={
                  s.email && !running && !starting ? s.email : null
                }
                loading={starting}
                feed={b.feed}
                subscribeActivity={b.subscribeActivity}
                onStart={async (password, email) => {
                  await action("start", { email, password });
                }}
                onSubmitTotp={async (code) => {
                  await action("answer", { id: s.attempt?.id, code });
                }}
              />
            )}
            {tab === "Connect" && (
              <Connect s={s} status={status} action={action} />
            )}
            {tab === "Settings" && (
              <Settings s={s} action={action} locked={running || starting} />
            )}
            {tab === "Backup" && (
              <section className="settings-card">
                <BackupPanel
                  isRunning={running}
                  busy={backup.busy}
                  progress={backup.progress}
                  result={backup.result}
                  error={backup.error}
                  web
                  onBackup={() => void action("export")}
                />
                {backup.result && (
                  <div className="download">
                    <a href="/api/download" download>
                      Download ZIP
                    </a>
                    <span>
                      Available until{" "}
                      {new Date(backup.expires * 1000).toLocaleTimeString()}
                    </span>
                  </div>
                )}
              </section>
            )}
          </>
        )}
      </main>
    </div>
  );
}

export default function Web() {
  const bridge = useWebBridge();
  if (bridge.session === "")
    return <Admin action={bridge.action} message={bridge.message} />;
  if (!bridge.session || !bridge.state)
    return (
      <p className="notice">
        {bridge.offline ? "Connection lost. Retrying…" : "Connecting…"}
      </p>
    );
  return <Console key={bridge.session} b={bridge} s={bridge.state} />;
}
const root = createRoot(document.getElementById("root")!);
root.render(
  location.protocol === "https:" && window.isSecureContext ? (
    <Web />
  ) : (
    <p className="error-text">
      Open the trusted HTTPS address to manage TutaBridge.
    </p>
  ),
);
