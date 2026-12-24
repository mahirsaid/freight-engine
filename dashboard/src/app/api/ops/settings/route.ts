import { NextResponse } from "next/server";
import type { OperationalSettings } from "@/components/SettingsBlueprint";

const FREIGHT_ENGINE_URL =
  process.env.FREIGHT_ENGINE_URL ?? "http://127.0.0.1:3000";

function isOperationalSettings(value: unknown): value is OperationalSettings {
  if (typeof value !== "object" || value === null) return false;
  const v = value as Record<string, unknown>;
  const t = v.featureToggles;
  if (typeof t !== "object" || t === null) return false;
  const ft = t as Record<string, unknown>;
  return (
    typeof v.quoteTtlMinutes === "number" &&
    v.quoteTtlMinutes >= 5 &&
    v.quoteTtlMinutes <= 120 &&
    typeof v.strictestItemInheritance === "boolean" &&
    typeof v.ltlToFlatbedCutoffLbs === "number" &&
    v.ltlToFlatbedCutoffLbs >= 500 &&
    v.ltlToFlatbedCutoffLbs <= 15000 &&
    typeof ft.enableParadeDbSearch === "boolean" &&
    typeof ft.enablePuckBuilder === "boolean" &&
    typeof ft.enableFlagsmithSync === "boolean"
  );
}

export async function GET() {
  try {
    const res = await fetch(`${FREIGHT_ENGINE_URL}/ops/settings`, {
      cache: "no-store",
    });
    const data: unknown = await res.json();
    return NextResponse.json(data, { status: res.status });
  } catch {
    return NextResponse.json(
      { error: "Unable to reach freight-engine /ops/settings" },
      { status: 502 },
    );
  }
}

export async function PUT(request: Request) {
  let body: unknown;
  try {
    body = await request.json();
  } catch {
    return NextResponse.json({ error: "Invalid JSON body" }, { status: 400 });
  }

  if (!isOperationalSettings(body)) {
    return NextResponse.json(
      { error: "Invalid operational settings payload" },
      { status: 400 },
    );
  }

  try {
    const res = await fetch(`${FREIGHT_ENGINE_URL}/ops/settings`, {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
      cache: "no-store",
    });
    const data: unknown = await res.json();
    return NextResponse.json(data, { status: res.status });
  } catch {
    return NextResponse.json(
      { error: "Unable to save settings to freight-engine" },
      { status: 502 },
    );
  }
}