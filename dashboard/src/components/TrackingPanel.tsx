"use client";

import { useState } from "react";

interface TrackingPanelProps {
  latestShipmentId: string;
}

interface TrackingLogEntry {
  status_code: string;
  terminal_location: string;
  accepted_commands: number;
  sentAt: string;
}

const TRACKING_STATUSES = [
  "PICKUP_SCHEDULED",
  "PICKED_UP",
  "TERMINAL_TRANSFER",
  "OUT_FOR_DELIVERY",
  "DELIVERED",
  "EXCEPTION",
] as const;

export default function TrackingPanel({ latestShipmentId }: TrackingPanelProps) {
  const [customShipmentId, setCustomShipmentId] = useState<string | null>(null);
  const shipmentId = customShipmentId ?? latestShipmentId;
  const [statusCode, setStatusCode] = useState<string>("PICKED_UP");
  const [externalRef, setExternalRef] = useState("P44-TEST-001");
  const [terminalLocation, setTerminalLocation] = useState("Orlando, FL");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [logs, setLogs] = useState<TrackingLogEntry[]>([]);

  async function sendWebhook() {
    if (!shipmentId.trim()) {
      setError("Enter a shipment_id (or complete Checkout above first).");
      return;
    }
    setError(null);
    setBusy(true);
    try {
      const now = Math.floor(Date.now() / 1000);
      const payload = {
        shipment_id: shipmentId.trim(),
        external_tracking_ref: externalRef.trim(),
        status_code: statusCode,
        occurred_at_unix_secs: now,
        predicted_eta_unix_secs: now + 86400,
        terminal_location: terminalLocation.trim() || null,
      };
      const res = await fetch("/api/freight/tracking", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(payload),
      });
      const text = await res.text();
      if (!res.ok) throw new Error(`HTTP ${res.status}: ${text}`);
      const parsed = JSON.parse(text) as { accepted_commands: number };
      setLogs((prev) => [
        {
          status_code: statusCode,
          terminal_location: terminalLocation,
          accepted_commands: parsed.accepted_commands,
          sentAt: new Date().toLocaleTimeString(),
        },
        ...prev,
      ]);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="rounded-xl border border-slate-800 bg-slate-900 p-5">
      <div className="mb-4">
        <h2 className="text-lg font-semibold text-white">
          5. Tracking &amp; Signed Webhook Simulator
        </h2>
        <p className="text-xs text-slate-400">
          Signs webhooks server-side with HMAC-SHA256 and enqueues outbox commands in{" "}
          <code>freight-server</code>. Sending <code>DELIVERED</code> emits 2 commands (milestone +
          gate-code scrub).
        </p>
      </div>

      {error && (
        <div className="mb-3 rounded border border-rose-700 bg-rose-950/60 p-2.5 text-xs text-rose-200">
          {error}
        </div>
      )}

      <div className="grid grid-cols-1 gap-3 md:grid-cols-4">
        <div>
          <label className="mb-1 block text-xs text-slate-400">Shipment ID (UUID)</label>
          <input
            value={shipmentId}
            onChange={(e) => setCustomShipmentId(e.target.value)}
            placeholder="Run checkout or paste UUID"
            className="w-full rounded border border-slate-700 bg-slate-950 px-2.5 py-1.5 font-mono text-xs"
          />
        </div>
        <div>
          <label className="mb-1 block text-xs text-slate-400">Milestone Status</label>
          <select
            value={statusCode}
            onChange={(e) => setStatusCode(e.target.value)}
            className="w-full rounded border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-xs"
          >
            {TRACKING_STATUSES.map((s) => (
              <option key={s} value={s}>
                {s}
              </option>
            ))}
          </select>
        </div>
        <div>
          <label className="mb-1 block text-xs text-slate-400">External Tracking Ref</label>
          <input
            value={externalRef}
            onChange={(e) => setExternalRef(e.target.value)}
            className="w-full rounded border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-xs"
          />
        </div>
        <div>
          <label className="mb-1 block text-xs text-slate-400">Terminal / Location</label>
          <input
            value={terminalLocation}
            onChange={(e) => setTerminalLocation(e.target.value)}
            className="w-full rounded border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-xs"
          />
        </div>
      </div>

      <div className="mt-4">
        <button
          onClick={() => void sendWebhook()}
          disabled={busy}
          className="rounded-lg bg-indigo-600 px-4 py-2 text-sm font-semibold text-white hover:bg-indigo-500 disabled:opacity-50"
        >
          {busy ? "Signing & Sending..." : "Send Signed Tracking Webhook"}
        </button>
      </div>

      {logs.length > 0 && (
        <div className="mt-4 space-y-2 border-t border-slate-800 pt-3">
          {logs.map((entry, idx) => (
            <div
              key={`${entry.sentAt}-${idx}`}
              className="flex flex-wrap items-center justify-between rounded border border-slate-800 bg-slate-950 px-3 py-2 text-xs"
            >
              <span className="font-semibold text-indigo-300">{entry.status_code}</span>
              <span className="text-slate-300">{entry.terminal_location || "—"}</span>
              <span className="text-emerald-400">
                202 Accepted ({entry.accepted_commands} outbox command
                {entry.accepted_commands === 1 ? "" : "s"})
              </span>
              <span className="text-slate-500">{entry.sentAt}</span>
            </div>
          ))}
        </div>
      )}
    </section>
  );
}