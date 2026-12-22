import { NextResponse, connection } from "next/server";
import type {
  IntegrationStatusItem,
  ServiceHealthItem,
  SystemStatusResponse,
} from "@/types/freight";

const FREIGHT_ENGINE_URL =
  process.env.FREIGHT_ENGINE_URL ?? "http://127.0.0.1:3000";
const PAYMENT_SERVICE_URL =
  process.env.PAYMENT_SERVICE_URL ?? "http://127.0.0.1:4000";

async function probeService(
  id: string,
  name: string,
  baseUrl: string
): Promise<ServiceHealthItem> {
  const url = `${baseUrl.replace(/\/$/, "")}/health`;
  try {
    const res = await fetch(url, {
      cache: "no-store",
      signal: AbortSignal.timeout(2500),
    });
    return {
      id,
      name,
      address: baseUrl,
      status: res.ok ? "Healthy" : "Offline",
      httpStatus: res.status,
    };
  } catch {
    return {
      id,
      name,
      address: baseUrl,
      status: "Offline",
      httpStatus: null,
    };
  }
}

const INTEGRATIONS: IntegrationStatusItem[] = [
  {
    category: "Freight Rates & Dispatch",
    provider: "Freightview API (QuotePort / DispatchPort)",
    owner: "freight-engine",
    mode: process.env.FREIGHTVIEW_MODE ?? "Local Mock (:9999)",
    credentialsInUi: "Read-Only (Server Env)",
  },
  {
    category: "Geo & Site Hazard",
    provider: "USPS RDI + OSM / HERE (GeoHazardPort)",
    owner: "freight-engine",
    mode: process.env.GEO_MODE ?? "Local Mock (:9999)",
    credentialsInUi: "Read-Only (Server Env)",
  },
  {
    category: "Tracking Webhooks",
    provider: "project44 / HMAC-SHA256 Ingest",
    owner: "freight-engine",
    mode: process.env.TRACKING_MODE ?? "Local Simulator (Server-Signed)",
    credentialsInUi: "Read-Only (Server Env)",
  },
  {
    category: "Payment & Escrow",
    provider: "Stripe Connect (PaymentProcessorPort)",
    owner: "payment-service",
    mode: process.env.PAYMENT_MODE ?? "Local Mock (:9999)",
    credentialsInUi: "Read-Only (Server Env)",
  },
];

export async function GET() {
  await connection();

  const services = await Promise.all([
    probeService("freight-engine", "Freight Delivery Engine", FREIGHT_ENGINE_URL),
    probeService("payment-service", "Payment & Escrow Service", PAYMENT_SERVICE_URL),
  ]);

  const payload: SystemStatusResponse = {
    checkedAt: new Date().toISOString(),
    services,
    integrations: INTEGRATIONS,
  };

  return NextResponse.json(payload, {
    headers: { "Cache-Control": "no-store" },
  });
}