import { useState, useCallback, useEffect, useRef } from "react";
import { pushFeed, type FeedItem } from "../activity";
import type { ActivityEvent, BridgeStats } from "../types";
import type { BackupProgress, BackupStats } from "./useBridge";

export interface Snapshot {
  phase:
    | "setup"
    | "stopped"
    | "starting"
    | "totp"
    | "connected"
    | "interrupted"
    | "reauth"
    | "stopping"
    | "invalid";
  email: string;
  version: string;
  host: string;
  imap_port: number;
  smtp_port: number;
  error: string | null;
  saved: boolean;
  can_reveal: boolean;
  test: boolean;
  sync_limit: number;
  strict: boolean;
  attempt: { id: string | null; owned: boolean; expires: number } | null;
  stats: BridgeStats;
  backup: {
    busy: boolean;
    progress: BackupProgress | null;
    result: BackupStats | null;
    error: string | null;
    expires: number;
  };
}

const errors: Record<number, string> = {
  400: "Check the account, code or settings and try again.",
  401: "Check your administration password or sign in again.",
  403: "Open the configured HTTPS address and reload this page.",
  409: "Another operation is in progress or this request has expired.",
  422: "Check the values and try again.",
  429: "Too many attempts. Wait a minute before trying again.",
  507: "The server needs at least 256 MiB of free space plus room for your export.",
};
type Action =
  | "login"
  | "logout"
  | "renew"
  | "start"
  | "answer"
  | "stop"
  | "reveal"
  | "rotate"
  | "settings"
  | "export";

export function useWebBridge() {
  const [session, setSession] = useState<string | null>(null);
  const [state, setState] = useState<Snapshot | null>(null);
  const [message, setMessage] = useState("");
  const [offline, setOffline] = useState(false);
  const [feed, setFeed] = useState<FeedItem[]>([]);
  const listeners = useRef(new Set<(e: ActivityEvent) => void>());
  const serial = useRef(0);
  const subscribeActivity = useCallback(
    (listener: (e: ActivityEvent) => void) => {
      const set = listeners.current;
      set.add(listener);
      return () => {
        set.delete(listener);
      };
    },
    [],
  );
  const clear = useCallback(() => {
    setSession("");
    setState(null);
    setFeed([]);
    setMessage("");
    setOffline(false);
  }, []);
  const restore = useCallback(async () => {
    try {
      const r = await fetch("/api/session", { cache: "no-store" });
      if (!r.ok) {
        clear();
        if (r.status !== 401)
          setMessage(errors[r.status] || "Session unavailable.");
        return;
      }
      setSession((await r.json()).csrf);
    } catch {
      clear();
      setMessage("Cannot reach the web service. Reload to reconnect.");
    }
  }, [clear]);
  useEffect(() => {
    const show = (event: PageTransitionEvent) => {
      if (event.persisted) location.reload();
    };
    window.addEventListener("pageshow", show);
    void Promise.resolve().then(restore);
    return () => window.removeEventListener("pageshow", show);
  }, [restore]);

  useEffect(() => {
    if (!session) return;
    let active = true;
    const source = new EventSource("/api/events");
    let last = 0;
    async function refresh() {
      try {
        const r = await fetch("/api/status", { cache: "no-store" });
        if (!active) return;
        if (r.status === 401) {
          clear();
          return;
        }
        if (!r.ok) throw Error();
        const data = await r.json();
        if (active) {
          setState(data);
          setOffline(false);
        }
      } catch {
        if (active) setOffline(true);
      }
    }
    source.onmessage = (event) => {
      if (!active) return;
      last = Date.now();
      const { state: next, activity } = JSON.parse(event.data) as {
        state: Snapshot;
        activity?: ActivityEvent;
      };
      setState(next);
      setOffline(false);
      if (activity) {
        const id = ++serial.current;
        const now = Date.now();
        setFeed((old) => pushFeed(old, activity, next.stats.clients, now, id));
        listeners.current.forEach((cb) => cb(activity));
      }
    };
    source.onerror = () => {
      if (active) void refresh();
    };
    void refresh();
    const timer = window.setInterval(() => {
      if (Date.now() - last > 6500) void refresh();
    }, 3500);
    return () => {
      active = false;
      clearInterval(timer);
      source.close();
    };
  }, [session, clear]);

  const action = useCallback(
    async (name: Action, body: object = {}) => {
      setMessage("");
      try {
        const result = await fetch("/api/" + name, {
          method: "POST",
          cache: "no-store",
          headers: {
            "Content-Type": "application/json",
            "X-CSRF-Token": session ?? "",
          },
          body: JSON.stringify(body),
          signal: AbortSignal.timeout(15000),
        });
        if (!result.ok) {
          if (result.status === 401) clear();
          setMessage(
            errors[result.status] ||
              "The operation failed. Check the service and its storage.",
          );
          return;
        }
        if (name === "login") await restore();
        if (name === "logout") clear();
        if (result.headers.get("content-type")?.includes("json"))
          return await result.json();
        return true;
      } catch {
        setMessage(
          "Connection lost. Check the current status before retrying.",
        );
      }
    },
    [session, restore, clear],
  );
  return { state, session, action, message, offline, subscribeActivity, feed };
}
