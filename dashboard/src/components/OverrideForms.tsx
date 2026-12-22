"use client";

import type {
  ConstructionOverride,
  GateOverride,
  GroundSurface,
  SiteOverrideInput,
  TurnaroundKind,
} from "@/types/freight";

interface OverrideFormsProps {
  siteOverrideMode: "NoneProvided" | "ConfirmedFinishedResidential" | "ActiveConstruction";
  onModeChange: (mode: "NoneProvided" | "ConfirmedFinishedResidential" | "ActiveConstruction") => void;
  construction: ConstructionOverride;
  onConstructionChange: (next: ConstructionOverride) => void;
  useGateOverride: boolean;
  onUseGateOverrideChange: (enabled: boolean) => void;
  gate: GateOverride;
  onGateChange: (next: GateOverride) => void;
}

export function buildSiteOverridePayload(
  mode: "NoneProvided" | "ConfirmedFinishedResidential" | "ActiveConstruction",
  construction: ConstructionOverride
): SiteOverrideInput {
  if (mode === "ActiveConstruction") {
    return { ActiveConstruction: construction };
  }
  return mode;
}

export default function OverrideForms({
  siteOverrideMode,
  onModeChange,
  construction,
  onConstructionChange,
  useGateOverride,
  onUseGateOverrideChange,
  gate,
  onGateChange,
}: OverrideFormsProps) {
  return (
    <div className="mt-4 space-y-4 rounded-lg border border-slate-800 bg-slate-950/60 p-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-2">
          <span className="text-xs font-medium text-slate-300">Site Override:</span>
          <select
            value={siteOverrideMode}
            onChange={(e) =>
              onModeChange(
                e.target.value as "NoneProvided" | "ConfirmedFinishedResidential" | "ActiveConstruction"
              )
            }
            className="rounded border border-slate-700 bg-slate-900 px-2.5 py-1 text-xs text-white"
          >
            <option value="NoneProvided">NoneProvided</option>
            <option value="ConfirmedFinishedResidential">ConfirmedFinishedResidential</option>
            <option value="ActiveConstruction">ActiveConstruction (Jobsite)</option>
          </select>
        </div>

        <label className="flex items-center gap-2 text-xs font-medium text-slate-300">
          <input
            type="checkbox"
            checked={useGateOverride}
            onChange={(e) => onUseGateOverrideChange(e.target.checked)}
          />
          Include Gated / Florida HOA Override
        </label>
      </div>

      {siteOverrideMode === "ActiveConstruction" && (
        <div className="grid grid-cols-1 gap-3 border-t border-slate-800 pt-3 md:grid-cols-4">
          <div>
            <label className="mb-1 block text-xs text-slate-400">Turnaround</label>
            <select
              value={construction.turnaround}
              onChange={(e) =>
                onConstructionChange({ ...construction, turnaround: e.target.value as TurnaroundKind })
              }
              className="w-full rounded border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-xs"
            >
              <option value="DriveThrough">DriveThrough</option>
              <option value="PavedCulDeSacOrDock">PavedCulDeSacOrDock</option>
              <option value="Insufficient">Insufficient</option>
            </select>
          </div>
          <div>
            <label className="mb-1 block text-xs text-slate-400">Ground Surface</label>
            <select
              value={construction.ground_surface}
              onChange={(e) =>
                onConstructionChange({
                  ...construction,
                  ground_surface: e.target.value as GroundSurface,
                })
              }
              className="w-full rounded border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-xs"
            >
              <option value="Paved">Paved</option>
              <option value="CompactedGravel">CompactedGravel</option>
              <option value="SoftDirtOrMud">SoftDirtOrMud</option>
            </select>
          </div>
          <div>
            <label className="mb-1 block text-xs text-slate-400">Superintendent Phone</label>
            <input
              value={construction.superintendent_phone}
              onChange={(e) =>
                onConstructionChange({ ...construction, superintendent_phone: e.target.value })
              }
              placeholder="407-555-0199"
              className="w-full rounded border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-xs"
            />
          </div>
          <div>
            <label className="mb-1 block text-xs text-slate-400">Gate Window</label>
            <input
              value={construction.gate_window}
              onChange={(e) =>
                onConstructionChange({ ...construction, gate_window: e.target.value })
              }
              placeholder="07:00-15:00 EST"
              className="w-full rounded border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-xs"
            />
          </div>
        </div>
      )}

      {useGateOverride && (
        <div className="grid grid-cols-1 gap-3 border-t border-slate-800 pt-3 md:grid-cols-4">
          <div>
            <label className="mb-1 block text-xs text-slate-400">
              Service Gate Clearance (in) — 168&quot; = 14ft
            </label>
            <input
              type="number"
              value={gate.service_gate_clearance_inches}
              onChange={(e) =>
                onGateChange({
                  ...gate,
                  service_gate_clearance_inches: Number(e.target.value) || 0,
                })
              }
              className="w-full rounded border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-xs"
            />
          </div>
          <div className="flex items-end pb-1.5">
            <label className="flex items-center gap-2 text-xs text-slate-300">
              <input
                type="checkbox"
                checked={gate.hoa_allows_53ft_semi}
                onChange={(e) => onGateChange({ ...gate, hoa_allows_53ft_semi: e.target.checked })}
              />
              HOA Allows 53&apos; Semi
            </label>
          </div>
          <div>
            <label className="mb-1 block text-xs text-slate-400">Gate Code / Guard Phone</label>
            <input
              value={gate.gate_code_or_guard_phone}
              onChange={(e) =>
                onGateChange({ ...gate, gate_code_or_guard_phone: e.target.value })
              }
              placeholder="#4421 / 305-555-0144"
              className="w-full rounded border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-xs"
            />
          </div>
          <div>
            <label className="mb-1 block text-xs text-slate-400">Permitted Vendor Hours</label>
            <input
              value={gate.vendor_hours}
              onChange={(e) => onGateChange({ ...gate, vendor_hours: e.target.value })}
              placeholder="08:00-17:00 M-F"
              className="w-full rounded border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-xs"
            />
          </div>
        </div>
      )}
    </div>
  );
}