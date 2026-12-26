
"use client";
import { CatalogSearch, type CatalogItemDto } from "@/components/CatalogSearch";
import DevApiSettings from "@/components/DevApiSettings";
import SettingsBlueprint from "@/components/SettingsBlueprint";
import OverrideForms, { buildSiteOverridePayload } from "@/components/OverrideForms";
import type { ConstructionOverride, GateOverride } from "@/types/freight";
import TrackingPanel from "@/components/TrackingPanel";
import { useCallback, useEffect, useState } from "react";
import type {
  CargoForm,

  CartLine,
  CheckoutOutcome,
  CheckoutRequest,
  DestinationAddress,
  DriverFairnessNotes,
  PackagingKind,

  QualifyHttpRequest,
  QuoteFlowRequest,
  QuoteOutcome,
  //SiteOverrideInput,
  SystemStatusResponse,
} from "@/types/freight";

const CARGO_FORMS: CargoForm[] = [
  "FullSlab",
  "RawBlockOrBoulder",
  "PalletizedBulkStone",
  "ArchitecturalCladdingOrCutToSize",
  "CratedTileOrMosaic",
];

const PACKAGING_KINDS: PackagingKind[] = [
  "SteelAFrame",
  "HardwoodAFrame",
  "PaddedVerticalCrate",
  "Ispm15HorizontalCrate",
  "BandedRigidPallet",
  "TimberDunnage",
  "Unpackaged",
];

function formatMoney(cents: number): string {
  return `$${(cents / 100).toLocaleString("en-US", {
    minimumFractionDigits: 2,
    maximumFractionDigits: 2,
  })}`;
}

export default function DashboardPage() {
  const [activeTab, setActiveTab] = useState<"buyer" | "admin">("buyer");

  // Live Ops Status
  const [sysStatus, setSysStatus] = useState<SystemStatusResponse | null>(null);
  const [statusLoading, setStatusLoading] = useState(false);

  // Origin & Destination
  const [originPostal, setOriginPostal] = useState("33178");
  const [originCountry, setOriginCountry] = useState("US");
  const [dest, setDest] = useState<DestinationAddress>({
    street: "4500 Industrial Pkwy",
    city: "Orlando",
    state: "FL",
    postal_code: "32809",
    country_code: "US",
  });

  // Cart
  const [cart, setCart] = useState<CartLine[]>([
    {
      line_id: 1,
      form: "FullSlab",
      packaging: "SteelAFrame",
      quantity: 1,
      net_weight_lbs: 8500,
      tare_weight_lbs: 1600,
      max_piece: { length_in: 120, width_or_thickness_in: 2, height_in: 70 },
    },
  ]);

  // Site Options
  const [liftgate, setLiftgate] = useState(false);
  const [appointment, setAppointment] = useState(true);
  const [unloadAssist, setUnloadAssist] = useState(false);
  const [siteOverrideMode, setSiteOverrideMode] = useState<
  "NoneProvided" | "ConfirmedFinishedResidential" | "ActiveConstruction"
>("NoneProvided");

const [constructionOverride, setConstructionOverride] = useState<ConstructionOverride>({
  turnaround: "DriveThrough",
  ground_surface: "Paved",
  superintendent_phone: "407-555-0199",
  gate_window: "07:00-15:00 EST",
});
const [useGateOverride, setUseGateOverride] = useState(false);
const [gateOverride, setGateOverride] = useState<GateOverride>({
  has_unobstructed_service_gate: true,
  allows_53ft_semi: true,
  guard_or_gate_contact: "#4421 / 305-555-0144",
  vendor_hours: "08:00-17:00 M-F",
});

  // API Responses
  const [qualifyResult, setQualifyResult] = useState<Record<string, unknown> | null>(null);
  const [quoteOutcome, setQuoteOutcome] = useState<QuoteOutcome | null>(null);
  const [checkoutOutcome, setCheckoutOutcome] = useState<CheckoutOutcome | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [nowSecs, setNowSecs] = useState<number>(0);

  // Checkout Form
  const [selectedQuoteId, setSelectedQuoteId] = useState("");
  const [paymentToken, setPaymentToken] = useState("pm_card_visa");
  const [driverNotes, setDriverNotes] = useState<DriverFairnessNotes>({
    turnaround_notes: "Wide paved drive-through dock",
    ground_surface: "Paved",
    unloading_equipment: "Slab boom forklift with scissor clamp",
    gate_details: "Open commercial dock, no gate",
    site_or_gate_contact: "407-555-0199",
    delivery_window: "08:00-16:00 EST",
  });
function handleSelectCatalogItem(item: CatalogItemDto) {
    let form: CargoForm = "PalletizedBulkStone";
    let packaging: PackagingKind = "BandedRigidPallet";
    let tareWeight = 150;
    let maxPiece = { length_in: 48, width_or_thickness_in: 40, height_in: 42 };
    let defaultUnits = 150;

    if (item.handling_class === "SLAB_VERTICAL") {
      form = "FullSlab";
      packaging = "SteelAFrame";
      tareWeight = 1600;
      maxPiece = { length_in: 120, width_or_thickness_in: 2, height_in: 70 };
      defaultUnits = 450;
    } else if (item.handling_class === "CRATED_FRAGILE") {
      form = "CratedTileOrMosaic";
      packaging = "Ispm15HorizontalCrate";
      tareWeight = 250;
      maxPiece = { length_in: 48, width_or_thickness_in: 40, height_in: 36 };
      defaultUnits = 150;
    }

    setCart([
      {
        line_id: 1,
        form,
        packaging,
        quantity: 1,
        net_weight_lbs: Math.max(100, Math.round(item.weight_lbs_unit * defaultUnits)),
        tare_weight_lbs: tareWeight,
        max_piece: maxPiece,
      },
    ]);
    setQuoteOutcome(null);
    setErrorMsg(null);
  }
  const refreshOpsStatus = useCallback(async () => {
    setStatusLoading(true);
    try {
      const res = await fetch("/api/ops/status", { cache: "no-store" });
      if (res.ok) {
        const data = (await res.json()) as SystemStatusResponse;
        setSysStatus(data);
      }
    } catch {
      // ignore transient poll error
    } finally {
      setStatusLoading(false);
    }
  }, []);

  useEffect(() => {
    let mounted = true;
    async function init() {
      const res = await fetch("/api/ops/status", { cache: "no-store" }).catch(() => null);
      if (mounted && res && res.ok) {
        const data = (await res.json()) as SystemStatusResponse;
        setSysStatus(data);
      }
    }
    void init();
    const id = setInterval(() => {
      void refreshOpsStatus();
    }, 10000);
    return () => {
      mounted = false;
      clearInterval(id);
    };
  }, [refreshOpsStatus]);

useEffect(() => {
  const tick = () => setNowSecs(Math.floor(Date.now() / 1000));
  const initTimer = setTimeout(tick, 0);
  const id = setInterval(tick, 1000);
  return () => {
    clearTimeout(initTimer);
    clearInterval(id);
  };
}, []);

  function updateCartLine(idx: number, patch: Partial<CartLine>) {
    setCart((prev) => prev.map((line, i) => (i === idx ? { ...line, ...patch } : line)));
  }

  function addCartLine() {
    setCart((prev) => [
      ...prev,
      {
        line_id: prev.length + 1,
        form: "CratedTileOrMosaic",
        packaging: "Ispm15HorizontalCrate",
        quantity: 1,
        net_weight_lbs: 1200,
        tare_weight_lbs: 350,
        max_piece: { length_in: 48, width_or_thickness_in: 40, height_in: 36 },
      },
    ]);
  }

  function removeCartLine(idx: number) {
    setCart((prev) => prev.filter((_, i) => i !== idx));
  }

  async function handleQualify() {
    setErrorMsg(null);
    setBusyAction("qualify");
    
    try {
      const payload: QualifyHttpRequest = {
        address: dest,
        qualification: {
          required_trailer_ft: 53,
          ltl_eligible: false,
          liftgate_requested: liftgate,
          appointment_required: appointment,
         site_override: buildSiteOverridePayload(siteOverrideMode, constructionOverride),
gate_override: useGateOverride ? gateOverride : null,
        },
      };
      const res = await fetch("/api/freight/qualify", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(payload),
      });
      const text = await res.text();
      if (!res.ok) throw new Error(`HTTP ${res.status}: ${text}`);
      setQualifyResult(JSON.parse(text) as Record<string, unknown>);
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  }

  async function handleQuotes() {
    setErrorMsg(null);
    setCheckoutOutcome(null);
    setBusyAction("quotes");
    try {
      const payload: QuoteFlowRequest = {
        origin_postal_code: originPostal,
        origin_country_code: originCountry,
        destination: dest,
        cart,
        liftgate_requested: liftgate,
        appointment_required: appointment,
        needs_unload_assist: unloadAssist,
     site_override: buildSiteOverridePayload(siteOverrideMode, constructionOverride),
gate_override: useGateOverride ? gateOverride : null,
      };
      const res = await fetch("/api/freight/quotes", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(payload),
      });
      const text = await res.text();
      if (!res.ok) throw new Error(`HTTP ${res.status}: ${text}`);
      const parsed = JSON.parse(text) as QuoteOutcome;
      setQuoteOutcome(parsed);
      if ("Quoted" in parsed && parsed.Quoted.shipments.length > 0) {
        setSelectedQuoteId(parsed.Quoted.shipments[0].locked_quote.quote_id);
      }
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  }

  async function handleCheckout() {
    if (!selectedQuoteId) {
      setErrorMsg("Generate and select a locked quote first.");
      return;
    }
    setErrorMsg(null);
    setBusyAction("checkout");
    try {
      const payload: CheckoutRequest = {
        quote_id: selectedQuoteId,
        payment_token: paymentToken,
        driver_notes: driverNotes,
        idempotency_key: `ui-${Date.now()}`,
      };
      const res = await fetch("/api/freight/checkout", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(payload),
      });
      const text = await res.text();
      if (!res.ok) throw new Error(`HTTP ${res.status}: ${text}`);
      setCheckoutOutcome(JSON.parse(text) as CheckoutOutcome);
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  }

  return (
    <div className="min-h-screen bg-slate-950 text-slate-100">
      {/* Top Bar */}
      <header className="border-b border-slate-800 bg-slate-900/90 px-6 py-4">
        <div className="mx-auto flex max-w-6xl flex-wrap items-center justify-between gap-4">
          <div>
            <h1 className="text-xl font-bold tracking-tight text-white">
              Freighty — Buyer &amp; Ops Dashboard
            </h1>
            <p className="text-xs text-slate-400">
              Heavy &amp; Fragile Freight Engine • Decoupled Payment &amp; Pluggable Adapters
            </p>
          </div>

          <div className="flex items-center gap-3">
            {sysStatus?.services.map((svc) => (
              <span
                key={svc.id}
                className={`inline-flex items-center gap-1.5 rounded-full px-3 py-1 text-xs font-medium ${
                  svc.status === "Healthy"
                    ? "bg-emerald-950 text-emerald-300 ring-1 ring-emerald-700"
                    : "bg-rose-950 text-rose-300 ring-1 ring-rose-700"
                }`}
              >
                <span
                  className={`h-2 w-2 rounded-full ${
                    svc.status === "Healthy" ? "bg-emerald-400" : "bg-rose-400"
                  }`}
                />
                {svc.id}: {svc.status}
              </span>
            ))}

            <div className="ml-2 flex rounded-lg bg-slate-800 p-1">
              <button
                onClick={() => setActiveTab("buyer")}
                className={`rounded-md px-3 py-1.5 text-xs font-semibold ${
                  activeTab === "buyer" ? "bg-blue-600 text-white" : "text-slate-300 hover:text-white"
                }`}
              >
                Freight Flow
              </button>
              <button
                onClick={() => setActiveTab("admin")}
                className={`rounded-md px-3 py-1.5 text-xs font-semibold ${
                  activeTab === "admin" ? "bg-blue-600 text-white" : "text-slate-300 hover:text-white"
                }`}
              >
                Admin Command Center
              </button>
            </div>
          </div>
        </div>
      </header>

      <main className="mx-auto max-w-6xl space-y-6 p-6">
        {errorMsg && (
          <div className="rounded-lg border border-rose-700 bg-rose-950/70 p-4 text-sm text-rose-200">
            <strong className="font-semibold">Error:</strong> {errorMsg}
          </div>
        )}

        {activeTab === "buyer" ? (
          <div className="space-y-6">
            {/* Step 1: Cargo & Packaging */}
            <section className="rounded-xl border border-slate-800 bg-slate-900 p-5">
              <div className="mb-4 flex items-center justify-between">
                <h2 className="text-lg font-semibold text-white">1. Cargo &amp; Packaging</h2>
                <button
                  onClick={addCartLine}
                  className="rounded-lg bg-slate-800 px-3 py-1.5 text-xs font-medium text-slate-200 hover:bg-slate-700"
                >
                  + Add Line
                </button>
              </div>

              <div className="space-y-4">
                {cart.map((line, idx) => (
                  <div
                    key={line.line_id}
                    className="grid grid-cols-2 gap-3 rounded-lg border border-slate-800 bg-slate-950/60 p-4 md:grid-cols-4"
                  >
                    <div>
                      <label className="mb-1 block text-xs text-slate-400">Cargo Form</label>
                      <select
                        value={line.form}
                        onChange={(e) => updateCartLine(idx, { form: e.target.value as CargoForm })}
                        className="w-full rounded border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-sm"
                      >
                        {CARGO_FORMS.map((f) => (
                          <option key={f} value={f}>
                            {f}
                          </option>
                        ))}
                      </select>
                    </div>

                    <div>
                      <label className="mb-1 block text-xs text-slate-400">Packaging</label>
                      <select
                        value={line.packaging}
                        onChange={(e) =>
                          updateCartLine(idx, { packaging: e.target.value as PackagingKind })
                        }
                        className="w-full rounded border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-sm"
                      >
                        {PACKAGING_KINDS.map((p) => (
                          <option key={p} value={p}>
                            {p}
                          </option>
                        ))}
                      </select>
                    </div>

                    <div>
                      <label className="mb-1 block text-xs text-slate-400">Net Weight (lbs)</label>
                      <input
                        type="number"
                        value={line.net_weight_lbs}
                        onChange={(e) =>
                          updateCartLine(idx, { net_weight_lbs: Number(e.target.value) || 0 })
                        }
                        className="w-full rounded border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-sm"
                      />
                    </div>

                    <div>
                      <label className="mb-1 block text-xs text-slate-400">Tare Weight (lbs)</label>
                      <input
                        type="number"
                        value={line.tare_weight_lbs}
                        onChange={(e) =>
                          updateCartLine(idx, { tare_weight_lbs: Number(e.target.value) || 0 })
                        }
                        className="w-full rounded border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-sm"
                      />
                    </div>

                    <div>
                      <label className="mb-1 block text-xs text-slate-400">Qty</label>
                      <input
                        type="number"
                        value={line.quantity}
                        onChange={(e) =>
                          updateCartLine(idx, { quantity: Number(e.target.value) || 1 })
                        }
                        className="w-full rounded border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-sm"
                      />
                    </div>

                    <div>
                      <label className="mb-1 block text-xs text-slate-400">Length (in)</label>
                      <input
                        type="number"
                        value={line.max_piece.length_in}
                        onChange={(e) =>
                          updateCartLine(idx, {
                            max_piece: { ...line.max_piece, length_in: Number(e.target.value) || 0 },
                          })
                        }
                        className="w-full rounded border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-sm"
                      />
                    </div>

                    <div>
                      <label className="mb-1 block text-xs text-slate-400">Width/Thick (in)</label>
                      <input
                        type="number"
                        value={line.max_piece.width_or_thickness_in}
                        onChange={(e) =>
                          updateCartLine(idx, {
                            max_piece: {
                              ...line.max_piece,
                              width_or_thickness_in: Number(e.target.value) || 0,
                            },
                          })
                        }
                        className="w-full rounded border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-sm"
                      />
                    </div>

                    <div className="flex items-end gap-2">
                      <div className="flex-1">
                        <label className="mb-1 block text-xs text-slate-400">Height (in)</label>
                        <input
                          type="number"
                          value={line.max_piece.height_in}
                          onChange={(e) =>
                            updateCartLine(idx, {
                              max_piece: { ...line.max_piece, height_in: Number(e.target.value) || 0 },
                            })
                          }
                          className="w-full rounded border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-sm"
                        />
                      </div>
                      {cart.length > 1 && (
                        <button
                          onClick={() => removeCartLine(idx)}
                          className="rounded border border-rose-800 px-2.5 py-1.5 text-xs text-rose-300 hover:bg-rose-950"
                        >
                          Remove
                        </button>
                      )}
                    </div>
                  </div>
                ))}
              </div>
            </section>
<CatalogSearch onSelectItem={handleSelectCatalogItem} />
            {/* Step 2: Origin, Destination & Site Qualification */}
            <section className="rounded-xl border border-slate-800 bg-slate-900 p-5">
              <h2 className="mb-4 text-lg font-semibold text-white">
                2. Lane, Destination &amp; Site Pre-Qualification
              </h2>

              <div className="grid grid-cols-1 gap-3 md:grid-cols-6">
                <div>
                  <label className="mb-1 block text-xs text-slate-400">Origin ZIP</label>
                  <input
                    value={originPostal}
                    onChange={(e) => setOriginPostal(e.target.value)}
                    className="w-full rounded border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-sm"
                  />
                </div>
                <div>
                  <label className="mb-1 block text-xs text-slate-400">Origin Country</label>
                  <input
                    value={originCountry}
                    onChange={(e) => setOriginCountry(e.target.value)}
                    className="w-full rounded border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-sm"
                  />
                </div>
                <div className="md:col-span-2">
                  <label className="mb-1 block text-xs text-slate-400">Dest Street</label>
                  <input
                    value={dest.street}
                    onChange={(e) => setDest({ ...dest, street: e.target.value })}
                    className="w-full rounded border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-sm"
                  />
                </div>
                <div>
                  <label className="mb-1 block text-xs text-slate-400">Dest City</label>
                  <input
                    value={dest.city}
                    onChange={(e) => setDest({ ...dest, city: e.target.value })}
                    className="w-full rounded border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-sm"
                  />
                </div>
                <div className="grid grid-cols-2 gap-2">
                  <div>
                    <label className="mb-1 block text-xs text-slate-400">State</label>
                    <input
                      value={dest.state}
                      onChange={(e) => setDest({ ...dest, state: e.target.value })}
                      className="w-full rounded border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-sm"
                    />
                  </div>
                  <div>
                    <label className="mb-1 block text-xs text-slate-400">Dest ZIP</label>
                    <input
                      value={dest.postal_code}
                      onChange={(e) => setDest({ ...dest, postal_code: e.target.value })}
                      className="w-full rounded border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-sm"
                    />
                  </div>
                </div>
              </div>

              <div className="mt-4 flex flex-wrap items-center gap-5 text-sm">
                <label className="flex items-center gap-2">
                  <input
                    type="checkbox"
                    checked={appointment}
                    onChange={(e) => setAppointment(e.target.checked)}
                  />
                  Delivery Appointment Required
                </label>
                <label className="flex items-center gap-2">
                  <input
                    type="checkbox"
                    checked={liftgate}
                    onChange={(e) => setLiftgate(e.target.checked)}
                  />
                  Liftgate Requested
                </label>
                <label className="flex items-center gap-2">
                  <input
                    type="checkbox"
                    checked={unloadAssist}
                    onChange={(e) => setUnloadAssist(e.target.checked)}
                  />
                  Needs Unload Assist
                </label>
                <div className="flex items-center gap-2">
                  <span className="text-xs text-slate-400">Site Override:</span>
                  <OverrideForms
  siteOverrideMode={siteOverrideMode}
  onModeChange={setSiteOverrideMode}
  construction={constructionOverride}
  onConstructionChange={setConstructionOverride}
  useGateOverride={useGateOverride}
  onUseGateOverrideChange={setUseGateOverride}
  gate={gateOverride}
  onGateChange={setGateOverride}
/>
                </div>
              </div>

              <div className="mt-5 flex flex-wrap gap-3">
                <button
                  onClick={handleQualify}
                  disabled={busyAction !== null}
                  className="rounded-lg border border-slate-600 bg-slate-800 px-4 py-2 text-sm font-medium text-white hover:bg-slate-700 disabled:opacity-50"
                >
                  {busyAction === "qualify" ? "Checking..." : "Check Site Qualification"}
                </button>
                <button
                  onClick={handleQuotes}
                  disabled={busyAction !== null}
                  className="rounded-lg bg-blue-600 px-4 py-2 text-sm font-semibold text-white hover:bg-blue-500 disabled:opacity-50"
                >
                  {busyAction === "quotes" ? "Quoting..." : "Generate Locked Quote"}
                </button>
              </div>

              {qualifyResult && (
                <pre className="mt-4 overflow-x-auto rounded-lg border border-slate-800 bg-slate-950 p-3 text-xs text-emerald-300">
                  {JSON.stringify(qualifyResult, null, 2)}
                </pre>
              )}
            </section>

            {/* Step 3: Locked Quotes */}
            {quoteOutcome && (
              <section className="rounded-xl border border-slate-800 bg-slate-900 p-5">
                <h2 className="mb-3 text-lg font-semibold text-white">3. Locked Quote &amp; Load Plan</h2>

                {"Quoted" in quoteOutcome ? (
                  <div className="space-y-4">
                    {quoteOutcome.Quoted.shipments.map((opt) => {
                      const ttlRemaining = Math.max(
                        0,
                        opt.locked_quote.expires_at_unix_secs - nowSecs
                      );
                      return (
                        <div
                          key={opt.locked_quote.quote_id}
                          className="rounded-lg border border-emerald-800/70 bg-slate-950 p-4"
                        >
                          <div className="flex flex-wrap items-center justify-between gap-2">
                            <div>
                              <span className="rounded bg-emerald-950 px-2 py-0.5 text-xs font-semibold text-emerald-300">
                                {opt.plan.derived_handling}
                              </span>
                              <span className="ml-2 text-sm font-semibold text-white">
                                {opt.locked_quote.carrier_code} — {opt.plan.requirements.equipment}
                              </span>
                            </div>
                            <div className="text-right">
                              <div className="text-xl font-bold text-emerald-400">
                                {formatMoney(opt.locked_quote.total_cents)}
                              </div>
                              <div className="text-xs text-slate-400">
                                Expires in {Math.floor(ttlRemaining / 60)}m {ttlRemaining % 60}s
                              </div>
                            </div>
                          </div>

                          <div className="mt-3 grid grid-cols-2 gap-2 text-xs text-slate-300 md:grid-cols-4">
                            <div>Net: {opt.plan.total_net_lbs} lbs</div>
                            <div>Tare: {opt.plan.total_tare_lbs} lbs</div>
                            <div>Gross: {opt.plan.total_gross_lbs} lbs</div>
                            <div>Air-Ride: {opt.plan.requirements.air_ride ? "Required" : "No"}</div>
                          </div>
                          <div className="mt-2 font-mono text-xs text-slate-400">
                            quote_id: {opt.locked_quote.quote_id}
                          </div>
                        </div>
                      );
                    })}
                  </div>
                ) : (
                  <pre className="overflow-x-auto rounded-lg border border-amber-800 bg-slate-950 p-3 text-xs text-amber-300">
                    {JSON.stringify(quoteOutcome, null, 2)}
                  </pre>
                )}
              </section>
            )}

            {/* Step 4: Driver Fairness & Checkout */}
            {quoteOutcome && "Quoted" in quoteOutcome && (
              <section className="rounded-xl border border-slate-800 bg-slate-900 p-5">
                <h2 className="mb-4 text-lg font-semibold text-white">
                  4. Driver-Fairness Dispatch &amp; Checkout
                </h2>

                <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
                  <div>
                    <label className="mb-1 block text-xs text-slate-400">Turnaround Notes</label>
                    <input
                      value={driverNotes.turnaround_notes}
                      onChange={(e) =>
                        setDriverNotes({ ...driverNotes, turnaround_notes: e.target.value })
                      }
                      className="w-full rounded border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-sm"
                    />
                  </div>
                  <div>
                    <label className="mb-1 block text-xs text-slate-400">Ground Surface</label>
                    <input
                      value={driverNotes.ground_surface}
                      onChange={(e) =>
                        setDriverNotes({ ...driverNotes, ground_surface: e.target.value })
                      }
                      className="w-full rounded border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-sm"
                    />
                  </div>
                  <div>
                    <label className="mb-1 block text-xs text-slate-400">Unloading Equipment</label>
                    <input
                      value={driverNotes.unloading_equipment}
                      onChange={(e) =>
                        setDriverNotes({ ...driverNotes, unloading_equipment: e.target.value })
                      }
                      className="w-full rounded border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-sm"
                    />
                  </div>
                  <div>
                    <label className="mb-1 block text-xs text-slate-400">Gate / Dock Details</label>
                    <input
                      value={driverNotes.gate_details}
                      onChange={(e) =>
                        setDriverNotes({ ...driverNotes, gate_details: e.target.value })
                      }
                      className="w-full rounded border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-sm"
                    />
                  </div>
                  <div>
                    <label className="mb-1 block text-xs text-slate-400">Site / Gate Contact</label>
                    <input
                      value={driverNotes.site_or_gate_contact}
                      onChange={(e) =>
                        setDriverNotes({ ...driverNotes, site_or_gate_contact: e.target.value })
                      }
                      className="w-full rounded border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-sm"
                    />
                  </div>
                  <div>
                    <label className="mb-1 block text-xs text-slate-400">Delivery Window</label>
                    <input
                      value={driverNotes.delivery_window}
                      onChange={(e) =>
                        setDriverNotes({ ...driverNotes, delivery_window: e.target.value })
                      }
                      className="w-full rounded border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-sm"
                    />
                  </div>
                </div>

                <div className="mt-4 flex flex-wrap items-end gap-4">
                  <div className="min-w-[260px] flex-1">
                    <label className="mb-1 block text-xs text-slate-400">
                      Neutral Payment Token (Pluggable Adapter — No Processor Lock-In)
                    </label>
                    <input
                      value={paymentToken}
                      onChange={(e) => setPaymentToken(e.target.value)}
                      className="w-full rounded border border-slate-700 bg-slate-950 px-2.5 py-1.5 font-mono text-sm"
                    />
                  </div>
                  <button
                    onClick={handleCheckout}
                    disabled={busyAction !== null}
                    className="rounded-lg bg-emerald-600 px-5 py-2 text-sm font-semibold text-white hover:bg-emerald-500 disabled:opacity-50"
                  >
                    {busyAction === "checkout"
                      ? "Authorizing & Dispatching..."
                      : "Authorize, Dispatch & Capture"}
                  </button>
                </div>

                {checkoutOutcome && (
                  <div className="mt-4 rounded-lg border border-emerald-700 bg-emerald-950/40 p-4">
                    {"Captured" in checkoutOutcome ? (
                      <div className="space-y-1 text-sm">
                        <div className="font-semibold text-emerald-300">
                          Shipment Dispatched &amp; Payment Captured (
                          {formatMoney(checkoutOutcome.Captured.captured_cents)})
                        </div>
                        <div className="font-mono text-xs text-slate-300">
                          PRO #: {checkoutOutcome.Captured.pro_number}
                        </div>
                        <div className="font-mono text-xs text-slate-400">
                          order_id: {checkoutOutcome.Captured.order_id} | payment_id:{" "}
                          {checkoutOutcome.Captured.payment_id} | shipment_id:{" "}
                          {checkoutOutcome.Captured.shipment_id}
                        </div>
                      </div>
                    ) : (
                      <pre className="overflow-x-auto text-xs text-amber-300">
                        {JSON.stringify(checkoutOutcome, null, 2)}
                      </pre>
                    )}
                  </div>
                )}
              </section>
            )}
            <TrackingPanel
  latestShipmentId={
    checkoutOutcome && "Captured" in checkoutOutcome
      ? checkoutOutcome.Captured.shipment_id
      : ""
  }
/>
          </div>
        ) : (
          /* Admin Command Center */
          <div className="space-y-6">
            <section className="rounded-xl border border-slate-800 bg-slate-900 p-5">
              <div className="mb-4 flex items-center justify-between">
                <div>
                  <h2 className="text-lg font-semibold text-white">Live Service Health</h2>
                  <p className="text-xs text-slate-400">
                    Last checked: {sysStatus?.checkedAt ?? "checking..."}
                  </p>
                </div>
                <button
                  onClick={() => void refreshOpsStatus()}
                  disabled={statusLoading}
                  className="rounded-lg bg-slate-800 px-3 py-1.5 text-xs font-medium hover:bg-slate-700"
                >
                  {statusLoading ? "Refreshing..." : "Refresh Health"}
                </button>
              </div>

              <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
                {sysStatus?.services.map((svc) => (
                  <div
                    key={svc.id}
                    className="rounded-lg border border-slate-800 bg-slate-950 p-4"
                  >
                    <div className="flex items-center justify-between">
                      <span className="font-semibold text-white">{svc.name}</span>
                      <span
                        className={`rounded-full px-2.5 py-0.5 text-xs font-medium ${
                          svc.status === "Healthy"
                            ? "bg-emerald-950 text-emerald-300"
                            : "bg-rose-950 text-rose-300"
                        }`}
                      >
                        {svc.status} {svc.httpStatus ? `(HTTP ${svc.httpStatus})` : ""}
                      </span>
                    </div>
                    <div className="mt-1 font-mono text-xs text-slate-400">{svc.address}</div>
                  </div>
                ))}
              </div>
            </section>

            <section className="rounded-xl border border-slate-800 bg-slate-900 p-5">
              <h2 className="mb-1 text-lg font-semibold text-white">
                Connected APIs &amp; Pluggable Adapters (Read-Only)
              </h2>
              <p className="mb-4 text-xs text-slate-400">
                Zero secrets or API keys are ever sent to the browser. To swap providers or rotate
                keys, update server environment config or adapter implementations.
              </p>

              <div className="overflow-x-auto">
                <table className="w-full text-left text-sm">
                  <thead className="border-b border-slate-800 text-xs text-slate-400">
                    <tr>
                      <th className="py-2 pr-4">Category</th>
                      <th className="py-2 pr-4">Adapter / Port</th>
                      <th className="py-2 pr-4">Owner Service</th>
                      <th className="py-2 pr-4">Mode</th>
                      <th className="py-2">Credentials</th>
                    </tr>
                  </thead>
                  <tbody className="divide-y divide-slate-800/70 text-xs">
                    {sysStatus?.integrations.map((item) => (
                      <tr key={item.category}>
                        <td className="py-2.5 pr-4 font-medium text-white">{item.category}</td>
                        <td className="py-2.5 pr-4 font-mono text-slate-300">{item.provider}</td>
                        <td className="py-2.5 pr-4 text-slate-300">{item.owner}</td>
                        <td className="py-2.5 pr-4 text-slate-300">{item.mode}</td>
                        <td className="py-2.5">
                          <span className="rounded bg-slate-800 px-2 py-0.5 text-slate-300">
                            {item.credentialsInUi}
                          </span>
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            </section>
            <SettingsBlueprint />
            {/* 4. Password-Protected Dev API & Encrypted Provider Settings */}
            <DevApiSettings />
          </div>
        )}
      </main>
    </div>
  );
}