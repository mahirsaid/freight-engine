
"use client";

import React, { useCallback, useEffect, useState } from "react";

type ServiceKind = "freight" | "payment";

interface ProviderSummary {
  provider_key: string;
  display_name?: string | null;
  base_url: string;
  has_secret?: boolean;
  secret_hint?: string | null;
  updated_at?: string | null;
  updated_by?: string | null;
}

interface DraftValues {
  base_url: string;
  api_key: string;
  showKey: boolean;
}

interface DevApiSettingsProps {
  onProviderUpdated?: () => void;
}

function LockIcon({ className = "h-4 w-4" }: { className?: string }) {
  return (
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={2} className={className}>
      <rect x="3" y="11" width="18" height="11" rx="2" />
      <path d="M7 11V7a5 5 0 0 1 10 0v4" />
    </svg>
  );
}

function UnlockIcon({ className = "h-4 w-4" }: { className?: string }) {
  return (
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={2} className={className}>
      <rect x="3" y="11" width="18" height="11" rx="2" />
      <path d="M7 11V7a5 5 0 0 1 9.9-1" />
    </svg>
  );
}

function KeyIcon({ className = "h-5 w-5" }: { className?: string }) {
  return (
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={2} className={className}>
      <circle cx="7.5" cy="15.5" r="5.5" />
      <path d="m21 2-9.6 9.6" />
      <path d="m15.5 7.5 3 3L22 7l-3-3" />
    </svg>
  );
}

function EyeIcon({ off = false, className = "h-3.5 w-3.5" }: { off?: boolean; className?: string }) {
  return off ? (
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={2} className={className}>
      <path d="M17.94 17.94A10.94 10.94 0 0 1 12 20c-7 0-11-8-11-8a21.77 21.77 0 0 1 5.06-5.94" />
      <path d="M9.9 4.24A10.94 10.94 0 0 1 12 4c7 0 11 8 11 8a21.8 21.8 0 0 1-2.16 3.19" />
      <line x1="1" y1="1" x2="23" y2="23" />
    </svg>
  ) : (
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={2} className={className}>
      <path d="M1 12s4-8 11-8 11 8 11 8-4 8-11 8-11-8-11-8z" />
      <circle cx="12" cy="12" r="3" />
    </svg>
  );
}

export default function DevApiSettings({ onProviderUpdated }: DevApiSettingsProps) {
  const [unlocked, setUnlocked] = useState(false);
  const [checkingSession, setCheckingSession] = useState(true);
  const [password, setPassword] = useState("");
  const [unlocking, setUnlocking] = useState(false);
  const [loadingProviders, setLoadingProviders] = useState(false);

  const [freightProviders, setFreightProviders] = useState<ProviderSummary[]>([]);
  const [paymentProviders, setPaymentProviders] = useState<ProviderSummary[]>([]);
  const [drafts, setDrafts] = useState<Record<string, DraftValues>>({});
  const [savingKey, setSavingKey] = useState<string | null>(null);

  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const draftId = (service: ServiceKind, key: string) => `${service}:${key}`;

  const seedDrafts = useCallback((freight: ProviderSummary[], payment: ProviderSummary[]) => {
    const next: Record<string, DraftValues> = {};
    for (const p of freight) {
      next[draftId("freight", p.provider_key)] = {
        base_url: p.base_url ?? "",
        api_key: "",
        showKey: false,
      };
    }
    for (const p of payment) {
      next[draftId("payment", p.provider_key)] = {
        base_url: p.base_url ?? "",
        api_key: "",
        showKey: false,
      };
    }
    setDrafts(next);
  }, []);

  const fetchProviders = useCallback(async () => {
    setLoadingProviders(true);
    setError(null);
    try {
      const res = await fetch("/api/ops/providers", { cache: "no-store" });
      if (res.status === 401) {
        setUnlocked(false);
        setFreightProviders([]);
        setPaymentProviders([]);
        return;
      }
      const data = await res.json();
      if (!res.ok) {
        throw new Error(data.error || `HTTP ${res.status}`);
      }
      const freight = Array.isArray(data.freight) ? (data.freight as ProviderSummary[]) : [];
      const payment = Array.isArray(data.payment) ? (data.payment as ProviderSummary[]) : [];
      setFreightProviders(freight);
      setPaymentProviders(payment);
      seedDrafts(freight, payment);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Failed to load providers.");
    } finally {
      setLoadingProviders(false);
    }
  }, [seedDrafts]);

  useEffect(() => {
    let active = true;
    (async () => {
      try {
        const res = await fetch("/api/ops/unlock", { cache: "no-store" });
        const data = await res.json();
        if (!active) return;
        const isUnlocked = Boolean(data.unlocked);
        setUnlocked(isUnlocked);
        if (isUnlocked) {
          await fetchProviders();
        }
      } catch {
        // Keep locked on initial probe failure
      } finally {
        if (active) setCheckingSession(false);
      }
    })();
    return () => {
      active = false;
    };
  }, [fetchProviders]);

  const handleUnlock = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!password) return;
    setUnlocking(true);
    setError(null);
    setNotice(null);
    const submittedPassword = password;
    setPassword("");
    try {
      const res = await fetch("/api/ops/unlock", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ password: submittedPassword }),
      });
      const data = await res.json();
      if (!res.ok) {
        throw new Error(data.error || "Unlock failed.");
      }
      setUnlocked(true);
      setNotice("Dev API session unlocked for 15 minutes (HttpOnly cookie).");
      await fetchProviders();
    } catch (err) {
      setError(err instanceof Error ? err.message : "Unlock failed.");
    } finally {
      setUnlocking(false);
    }
  };

  const handleLock = async () => {
    setError(null);
    setNotice(null);
    await fetch("/api/ops/unlock", { method: "DELETE" });
    setUnlocked(false);
    setFreightProviders([]);
    setPaymentProviders([]);
    setDrafts({});
    setNotice("Dev API session locked.");
  };

  const updateDraft = (id: string, patch: Partial<DraftValues>) => {
    setDrafts((prev) => {
      const current = prev[id] ?? { base_url: "", api_key: "", showKey: false };
      return { ...prev, [id]: { ...current, ...patch } };
    });
  };

  const handleSaveProvider = async (
    service: ServiceKind,
    provider: ProviderSummary,
    clearSecret = false
  ) => {
    const id = draftId(service, provider.provider_key);
    const draft = drafts[id];
    if (!draft || !draft.base_url.trim()) {
      setError(`Base URL is required for ${provider.provider_key}.`);
      return;
    }

    setSavingKey(id);
    setError(null);
    setNotice(null);

    try {
      const res = await fetch("/api/ops/providers", {
        method: "PUT",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          service,
          provider_key: provider.provider_key,
          display_name: provider.display_name ?? undefined,
          base_url: draft.base_url.trim(),
          ...(clearSecret
            ? { clear_secret: true }
            : draft.api_key
            ? { api_key: draft.api_key }
            : {}),
        }),
      });

      if (res.status === 401) {
        setUnlocked(false);
        throw new Error("Session expired. Please unlock again.");
      }

      const data = await res.json();
      if (!res.ok) {
        throw new Error(data.error || `Failed to update ${provider.provider_key}.`);
      }

      updateDraft(id, { api_key: "", showKey: false });
      setNotice(
        clearSecret
          ? `Cleared stored secret for ${provider.provider_key} and updated live endpoint.`
          : `Saved ${provider.provider_key} and hot-reloaded live adapter.`
      );
      await fetchProviders();
      onProviderUpdated?.();
    } catch (err) {
      setError(err instanceof Error ? err.message : "Failed to save provider.");
    } finally {
      setSavingKey(null);
    }
  };

  const renderProviderList = (service: ServiceKind, title: string, list: ProviderSummary[]) => (
    <div className="space-y-3">
      <h4 className="text-xs font-semibold uppercase tracking-wider text-slate-400">{title}</h4>
      {list.length === 0 ? (
        <div className="rounded-lg border border-slate-800 bg-slate-950/60 p-4 text-xs text-slate-400">
          No providers returned.
        </div>
      ) : (
        <div className="space-y-3">
          {list.map((p) => {
            const id = draftId(service, p.provider_key);
            const draft = drafts[id] ?? { base_url: p.base_url ?? "", api_key: "", showKey: false };
            const isSaving = savingKey === id;
            const hasSecret = Boolean(p.has_secret ?? p.secret_hint);

            return (
              <div
                key={id}
                className="rounded-lg border border-slate-800 bg-slate-950/70 p-4 space-y-3"
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-2">
                    <span className="text-sm font-semibold text-white">
                      {p.display_name || p.provider_key}
                    </span>
                    <span className="rounded bg-slate-800 px-2 py-0.5 font-mono text-[11px] text-slate-300">
                      {p.provider_key}
                    </span>
                  </div>
                  <span
                    className={`rounded-full px-2.5 py-0.5 text-[11px] font-medium ${
                      hasSecret
                        ? "bg-emerald-950/80 text-emerald-300 border border-emerald-800/70"
                        : "bg-slate-800 text-slate-400 border border-slate-700"
                    }`}
                  >
                    {hasSecret
                      ? `Secret: ${p.secret_hint || "Configured"}`
                      : "No Secret Stored"}
                  </span>
                </div>

                <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
                  <div>
                    <label className="mb-1 block text-[11px] font-medium text-slate-400">
                      Base URL
                    </label>
                    <input
                      type="url"
                      value={draft.base_url}
                      onChange={(e) => updateDraft(id, { base_url: e.target.value })}
                      placeholder="https://..."
                      className="w-full rounded-md border border-slate-700 bg-slate-900 px-3 py-1.5 font-mono text-xs text-slate-100 placeholder-slate-500 focus:border-blue-500 focus:outline-none"
                    />
                  </div>

                  <div>
                    <label className="mb-1 block text-[11px] font-medium text-slate-400">
                      API Key / Secret (write-only)
                    </label>
                    <div className="relative">
                      <input
                        type={draft.showKey ? "text" : "password"}
                        value={draft.api_key}
                        onChange={(e) => updateDraft(id, { api_key: e.target.value })}
                        autoComplete="new-password"
                        placeholder={
                          hasSecret ? "Leave blank to keep existing secret" : "Enter API key / secret"
                        }
                        className="w-full rounded-md border border-slate-700 bg-slate-900 px-3 py-1.5 pr-8 font-mono text-xs text-slate-100 placeholder-slate-500 focus:border-blue-500 focus:outline-none"
                      />
                      <button
                        type="button"
                        onClick={() => updateDraft(id, { showKey: !draft.showKey })}
                        className="absolute right-2 top-1/2 -translate-y-1/2 text-slate-400 hover:text-slate-200"
                        aria-label={draft.showKey ? "Hide secret input" : "Show secret input"}
                      >
                        <EyeIcon off={draft.showKey} />
                      </button>
                    </div>
                  </div>
                </div>

                <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
                  <span className="text-[11px] text-slate-500">
                    {p.updated_at ? `Updated ${p.updated_at}` : "Using startup env / default"}
                    {p.updated_by ? ` by ${p.updated_by}` : ""}
                  </span>

                  <div className="flex items-center gap-2">
                    {hasSecret && (
                      <button
                        type="button"
                        disabled={isSaving}
                        onClick={() => handleSaveProvider(service, p, true)}
                        className="inline-flex items-center gap-1 rounded-md border border-rose-800/70 bg-rose-950/60 px-2.5 py-1 text-xs font-medium text-rose-200 hover:bg-rose-900/70 disabled:opacity-50"
                      >
                        Clear Secret
                      </button>
                    )}
                    <button
                      type="button"
                      disabled={isSaving}
                      onClick={() => handleSaveProvider(service, p, false)}
                      className="inline-flex items-center gap-1.5 rounded-md bg-blue-600 px-3 py-1 text-xs font-semibold text-white hover:bg-blue-500 disabled:opacity-50"
                    >
                      {isSaving ? "Saving..." : "Save & Hot-Reload"}
                    </button>
                  </div>
                </div>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );

  return (
    <div className="rounded-xl border border-slate-800 bg-slate-900 p-6 text-slate-100 shadow-lg space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h3 className="flex items-center gap-2 text-lg font-bold text-white">
            <KeyIcon className="h-5 w-5 text-amber-400" />
            Dev API &amp; Encrypted Provider Settings
          </h3>
          <p className="mt-0.5 text-xs text-slate-400">
            Split-ownership AES-256-GCM config with live ArcSwap hot-reload. Secrets are write-only and never returned to the browser.
          </p>
        </div>

        {unlocked && (
          <div className="flex items-center gap-2">
            <span className="inline-flex items-center gap-1 rounded-full border border-emerald-800 bg-emerald-950/80 px-2.5 py-1 text-xs font-medium text-emerald-300">
              <UnlockIcon className="h-3.5 w-3.5" />
              Unlocked (HttpOnly)
            </span>
            <button
              type="button"
              onClick={fetchProviders}
              disabled={loadingProviders}
              className="inline-flex items-center gap-1 rounded-md border border-slate-700 bg-slate-800 px-2.5 py-1.5 text-xs font-medium text-slate-200 hover:bg-slate-700 disabled:opacity-50"
            >
              {loadingProviders ? "Refreshing..." : "Refresh"}
            </button>
            <button
              type="button"
              onClick={handleLock}
              className="inline-flex items-center gap-1 rounded-md border border-slate-700 bg-slate-800 px-2.5 py-1.5 text-xs font-medium text-slate-200 hover:bg-slate-700"
            >
              <LockIcon className="h-3.5 w-3.5" />
              Lock
            </button>
          </div>
        )}
      </div>

      {error && (
        <div className="rounded-lg border border-rose-800 bg-rose-950/70 px-3 py-2 text-xs text-rose-200">
          {error}
        </div>
      )}

      {notice && (
        <div className="rounded-lg border border-emerald-800 bg-emerald-950/70 px-3 py-2 text-xs text-emerald-200">
          {notice}
        </div>
      )}

      {checkingSession ? (
        <div className="text-xs text-slate-400">Checking Dev API session...</div>
      ) : !unlocked ? (
        <form onSubmit={handleUnlock} className="flex flex-col gap-3 sm:flex-row sm:items-end">
          <div className="flex-1">
            <label className="mb-1 block text-xs font-medium text-slate-300">
              Dev Operations Password
            </label>
            <input
              type="password"
              value={password}
              onChange={(e) => setPassword(e.target.value)}
              placeholder="Enter Argon2id-verified ops password"
              autoComplete="current-password"
              className="w-full rounded-md border border-slate-700 bg-slate-950 px-3 py-2 text-sm text-slate-100 placeholder-slate-500 focus:border-amber-500 focus:outline-none"
            />
          </div>
          <button
            type="submit"
            disabled={unlocking || !password}
            className="inline-flex items-center justify-center gap-2 rounded-md bg-amber-600 px-4 py-2 text-sm font-semibold text-white hover:bg-amber-500 disabled:opacity-50"
          >
            <LockIcon className="h-4 w-4" />
            {unlocking ? "Unlocking..." : "Unlock Dev APIs"}
          </button>
        </form>
      ) : (
        <div className="space-y-6">
          {renderProviderList("freight", "Freight Engine (:3000) — freight_postgres", freightProviders)}
          {renderProviderList("payment", "Payment Service (:4000) — payment_postgres", paymentProviders)}
        </div>
      )}
    </div>
  );
}