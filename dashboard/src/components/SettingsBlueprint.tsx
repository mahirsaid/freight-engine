"use client";

import { useState } from "react";
import Form, { type IChangeEvent } from "@rjsf/core";
import type { RJSFSchema, UiSchema } from "@rjsf/utils";
import { customizeValidator } from "@rjsf/validator-ajv8";

export interface OperationalSettings {
  quoteTtlMinutes: number;
  strictestItemInheritance: boolean;
  ltlToFlatbedCutoffLbs: number;
  featureToggles: {
    activeConstructionOverride: boolean;
    gatedHoaOverride: boolean;
    partnerShuttleFallback: boolean;
    trackingWebhookSimulator: boolean;
  };
}
const validator = customizeValidator<OperationalSettings>();
const DEFAULT_SETTINGS: OperationalSettings = {
  quoteTtlMinutes: 15,
  strictestItemInheritance: true,
  ltlToFlatbedCutoffLbs: 0,
  featureToggles: {
    activeConstructionOverride: true,
    gatedHoaOverride: true,
    partnerShuttleFallback: false,
    trackingWebhookSimulator: true,
  },
};

const SETTINGS_SCHEMA: RJSFSchema = {
  title: "Operational Freight Settings (Non-Secret)",
  description:
    "Schema-driven blueprint validated with AJV8. Secrets, API keys, and signing keys stay strictly in server environment variables.",
  type: "object",
  required: ["quoteTtlMinutes", "strictestItemInheritance", "ltlToFlatbedCutoffLbs"],
  properties: {
    quoteTtlMinutes: {
      type: "integer",
      title: "Quote TTL (Minutes)",
      description: "Hard expiry applied to locked freight quotes before checkout.",
      minimum: 5,
      maximum: 120,
      default: 15,
    },
    strictestItemInheritance: {
      type: "boolean",
      title: "Enforce Strictest-Item Inheritance",
      description:
        "Mixed carts automatically inherit AIR_RIDE, A_FRAME_REQUIRED, and NO_CROSS_DOCK.",
      default: true,
    },
    ltlToFlatbedCutoffLbs: {
      type: "integer",
      title: "Slab LTL-to-Flatbed Cutoff (lbs)",
      description:
        "Orders at or above this weight automatically skip standard LTL hub cross-docking (0 = always flatbed for slabs).",
      minimum: 0,
      maximum: 10000,
      default: 0,
    },
    featureToggles: {
      type: "object",
      title: "Feature Toggles",
      description: "Local blueprint flags ready for Flagsmith or DB-backed rollout.",
      properties: {
        activeConstructionOverride: {
          type: "boolean",
          title: "Active Construction 3-Input Override",
          default: true,
        },
        gatedHoaOverride: {
          type: "boolean",
          title: "Gated / HOA 3-Input Override",
          default: true,
        },
        partnerShuttleFallback: {
          type: "boolean",
          title: "Partner Shuttle Fallback (Phase 2)",
          default: false,
        },
        trackingWebhookSimulator: {
          type: "boolean",
          title: "Tracking Webhook Simulator (Local Dev)",
          default: true,
        },
      },
    },
  },
};

const UI_SCHEMA: UiSchema<OperationalSettings> = {
  "ui:submitButtonOptions": {
    submitText: "Validate & Save Draft",
    props: {
      className:
        "mt-4 rounded-lg bg-indigo-600 px-4 py-2 text-sm font-medium text-white hover:bg-indigo-500",
    },
  },
  quoteTtlMinutes: {
    "ui:help": "Recommended: 15–30 minutes for live spot LTL/flatbed rates.",
  },
  ltlToFlatbedCutoffLbs: {
    "ui:help": "Set to 0 to never allow raw slabs through LTL cross-docking.",
  },
};

export default function SettingsBlueprint() {
  const [formData, setFormData] = useState<OperationalSettings>(DEFAULT_SETTINGS);
  const [lastSavedAt, setLastSavedAt] = useState<string | null>(null);

  function handleChange(event: IChangeEvent<OperationalSettings>) {
    if (event.formData) {
      setFormData(event.formData);
    }
  }

  function handleSubmit(event: IChangeEvent<OperationalSettings>) {
    if (event.formData) {
      setFormData(event.formData);
      setLastSavedAt(new Date().toISOString());
    }
  }

  return (
    <section className="rounded-xl border border-slate-800 bg-slate-900 p-5">
      <div className="mb-4 flex flex-wrap items-center justify-between gap-2">
        <div>
          <h2 className="text-lg font-semibold text-white">
            Settings Blueprint (RJSF + AJV8)
          </h2>
          <p className="text-xs text-slate-400">
            Safe, non-secret operational controls validated by JSON Schema.
          </p>
        </div>
        <span className="rounded-full border border-amber-700/60 bg-amber-950/60 px-3 py-1 text-xs font-medium text-amber-300">
          Draft Mode — Local State Only
        </span>
      </div>

      <div className="rjsf-blueprint text-sm text-slate-200 [&_fieldset]:mt-4 [&_fieldset]:space-y-3 [&_fieldset]:rounded-lg [&_fieldset]:border [&_fieldset]:border-slate-800 [&_fieldset]:p-4 [&_input[type='number']]:mt-1 [&_input[type='number']]:w-full [&_input[type='number']]:max-w-xs [&_input[type='number']]:rounded-md [&_input[type='number']]:border [&_input[type='number']]:border-slate-700 [&_input[type='number']]:bg-slate-950 [&_input[type='number']]:px-3 [&_input[type='number']]:py-1.5 [&_input[type='number']]:text-slate-100 [&_label]:font-medium [&_legend]:px-1 [&_legend]:text-sm [&_legend]:font-semibold [&_legend]:text-white [&_.field-description]:mt-0.5 [&_.field-description]:text-xs [&_.field-description]:text-slate-400 [&_.help-block]:mt-1 [&_.help-block]:text-xs [&_.help-block]:text-slate-400">
        <Form
          schema={SETTINGS_SCHEMA}
          uiSchema={UI_SCHEMA}
          validator={validator}
          formData={formData}
          onChange={handleChange}
          onSubmit={handleSubmit}
        />
      </div>

      {lastSavedAt && (
        <div className="mt-4 rounded-lg border border-emerald-800/70 bg-emerald-950/50 p-3 text-xs text-emerald-200">
          <div className="font-semibold">
            Validated draft saved locally at {lastSavedAt}
          </div>
          <pre className="mt-2 overflow-x-auto text-[11px] text-emerald-100">
            {JSON.stringify(formData, null, 2)}
          </pre>
        </div>
      )}
    </section>
  );
}