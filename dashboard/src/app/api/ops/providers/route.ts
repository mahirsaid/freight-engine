import { NextResponse } from "next/server";
import { cookies } from "next/headers";
import { FREIGHT_UNLOCK_COOKIE, PAYMENT_UNLOCK_COOKIE } from "../unlock/route";

const FREIGHT_ENGINE_URL = process.env.FREIGHT_ENGINE_URL ?? "http://127.0.0.1:3000";
const PAYMENT_SERVICE_URL = process.env.PAYMENT_SERVICE_URL ?? "http://127.0.0.1:4000";
const PROVIDER_KEY_RE = /^[a-z0-9_-]{1,64}$/;

function clearUnlockCookies(res: NextResponse) {
  res.cookies.delete(FREIGHT_UNLOCK_COOKIE);
  res.cookies.delete(PAYMENT_UNLOCK_COOKIE);
  return res;
}

export async function GET() {
  const freightAdminToken = process.env.FREIGHT_ADMIN_TOKEN?.trim();
  const paymentAdminToken = process.env.PAYMENT_ADMIN_TOKEN?.trim();

  if (!freightAdminToken || !paymentAdminToken) {
    return NextResponse.json({ error: "Server admin tokens are not configured." }, { status: 503 });
  }

  const cookieStore = await cookies();
  const freightUnlock = cookieStore.get(FREIGHT_UNLOCK_COOKIE)?.value;
  const paymentUnlock = cookieStore.get(PAYMENT_UNLOCK_COOKIE)?.value;

  if (!freightUnlock || !paymentUnlock) {
    return NextResponse.json({ error: "Dev API session is locked." }, { status: 401 });
  }

  try {
    const [freightRes, paymentRes] = await Promise.all([
      fetch(`${FREIGHT_ENGINE_URL}/ops/providers`, {
        headers: {
          Authorization: `Bearer ${freightAdminToken}`,
          "x-dev-unlock": freightUnlock,
        },
        cache: "no-store",
        signal: AbortSignal.timeout(8000),
      }),
      fetch(`${PAYMENT_SERVICE_URL}/ops/providers`, {
        headers: {
          Authorization: `Bearer ${paymentAdminToken}`,
          "x-dev-unlock": paymentUnlock,
        },
        cache: "no-store",
        signal: AbortSignal.timeout(8000),
      }),
    ]);

    if (
      freightRes.status === 401 ||
      freightRes.status === 403 ||
      paymentRes.status === 401 ||
      paymentRes.status === 403
    ) {
      return clearUnlockCookies(
        NextResponse.json({ error: "Dev API unlock session expired or invalid." }, { status: 401 })
      );
    }

    if (!freightRes.ok || !paymentRes.ok) {
      const failedRes = !freightRes.ok ? freightRes : paymentRes;
      const errText = await failedRes.text().catch(() => "");
      return NextResponse.json(
        { error: errText || `Failed to load providers (${failedRes.status}).` },
        { status: 502 }
      );
    }

    const [freight, payment] = await Promise.all([freightRes.json(), paymentRes.json()]);
    return NextResponse.json({ freight, payment });
  } catch (err) {
    return NextResponse.json(
      { error: `Failed to fetch providers: ${err instanceof Error ? err.message : "unknown error"}` },
      { status: 502 }
    );
  }
}

export async function PUT(req: Request) {
  let body: unknown;
  try {
    body = await req.json();
  } catch {
    return NextResponse.json({ error: "Invalid JSON body." }, { status: 400 });
  }

  if (typeof body !== "object" || body === null) {
    return NextResponse.json({ error: "Request body must be an object." }, { status: 400 });
  }

  const record = body as Record<string, unknown>;
  const service = record.service;
  const providerKey = typeof record.provider_key === "string" ? record.provider_key.trim() : "";
  const baseUrl = typeof record.base_url === "string" ? record.base_url.trim() : "";
  const displayName = typeof record.display_name === "string" ? record.display_name.trim() : undefined;
  const apiKey = typeof record.api_key === "string" && record.api_key.length > 0 ? record.api_key : undefined;
  const clearSecret = record.clear_secret === true;

  if (service !== "freight" && service !== "payment") {
    return NextResponse.json({ error: "Invalid service; must be 'freight' or 'payment'." }, { status: 400 });
  }
  if (!PROVIDER_KEY_RE.test(providerKey)) {
    return NextResponse.json({ error: "Invalid provider_key format." }, { status: 400 });
  }
  if (!baseUrl) {
    return NextResponse.json({ error: "base_url is required." }, { status: 400 });
  }

  const isFreight = service === "freight";
  const upstreamUrl = isFreight ? FREIGHT_ENGINE_URL : PAYMENT_SERVICE_URL;
  const adminToken = (isFreight ? process.env.FREIGHT_ADMIN_TOKEN : process.env.PAYMENT_ADMIN_TOKEN)?.trim();
  const cookieStore = await cookies();
  const unlockToken = cookieStore.get(isFreight ? FREIGHT_UNLOCK_COOKIE : PAYMENT_UNLOCK_COOKIE)?.value;

  if (!adminToken) {
    return NextResponse.json({ error: "Server admin token is not configured." }, { status: 503 });
  }
  if (!unlockToken) {
    return NextResponse.json({ error: "Dev API session is locked." }, { status: 401 });
  }

  try {
    const upstreamRes = await fetch(
      `${upstreamUrl}/ops/providers/${encodeURIComponent(providerKey)}`,
      {
        method: "PUT",
        headers: {
          "Content-Type": "application/json",
          Authorization: `Bearer ${adminToken}`,
          "x-dev-unlock": unlockToken,
        },
        body: JSON.stringify({
          ...(displayName ? { display_name: displayName } : {}),
          base_url: baseUrl,
          ...(apiKey ? { api_key: apiKey } : {}),
          ...(clearSecret ? { clear_secret: true } : {}),
          updated_by: "dashboard-ops",
        }),
        cache: "no-store",
        signal: AbortSignal.timeout(8000),
      }
    );

    if (upstreamRes.status === 401 || upstreamRes.status === 403) {
      return clearUnlockCookies(
        NextResponse.json({ error: "Dev API unlock session expired or invalid." }, { status: 401 })
      );
    }

    const text = await upstreamRes.text();
    if (!upstreamRes.ok) {
      return NextResponse.json(
        { error: text || `Provider update failed (${upstreamRes.status}).` },
        { status: upstreamRes.status }
      );
    }

    return NextResponse.json(text ? JSON.parse(text) : { ok: true });
  } catch (err) {
    return NextResponse.json(
      { error: `Failed to update provider: ${err instanceof Error ? err.message : "unknown error"}` },
      { status: 502 }
    );
  }
}