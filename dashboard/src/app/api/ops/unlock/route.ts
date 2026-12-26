import { NextResponse } from "next/server";
import { cookies } from "next/headers";

export const FREIGHT_UNLOCK_COOKIE = "freighty_freight_unlock";
export const PAYMENT_UNLOCK_COOKIE = "freighty_payment_unlock";

const FREIGHT_ENGINE_URL = process.env.FREIGHT_ENGINE_URL ?? "http://127.0.0.1:3000";
const PAYMENT_SERVICE_URL = process.env.PAYMENT_SERVICE_URL ?? "http://127.0.0.1:4000";

interface UpstreamUnlockResponse {
  unlock_token: string;
  expires_at_unix_secs: number;
}

function cookieOptions(maxAgeSecs: number) {
  return {
    httpOnly: true,
    sameSite: "strict" as const,
    secure: process.env.NODE_ENV === "production",
    path: "/",
    maxAge: maxAgeSecs,
  };
}

export async function GET() {
  const cookieStore = await cookies();
  const freightUnlocked = Boolean(cookieStore.get(FREIGHT_UNLOCK_COOKIE)?.value);
  const paymentUnlocked = Boolean(cookieStore.get(PAYMENT_UNLOCK_COOKIE)?.value);

  return NextResponse.json({
    unlocked: freightUnlocked && paymentUnlocked,
    freightUnlocked,
    paymentUnlocked,
  });
}

export async function POST(req: Request) {
  const freightAdminToken = process.env.FREIGHT_ADMIN_TOKEN?.trim();
  const paymentAdminToken = process.env.PAYMENT_ADMIN_TOKEN?.trim();

  if (!freightAdminToken || !paymentAdminToken) {
    return NextResponse.json(
      { error: "Server admin tokens (FREIGHT_ADMIN_TOKEN / PAYMENT_ADMIN_TOKEN) are not configured." },
      { status: 503 }
    );
  }

  let body: unknown;
  try {
    body = await req.json();
  } catch {
    return NextResponse.json({ error: "Invalid JSON body." }, { status: 400 });
  }

  const password =
    typeof body === "object" && body !== null && "password" in body && typeof body.password === "string"
      ? body.password
      : "";

  if (!password) {
    return NextResponse.json({ error: "Password is required." }, { status: 400 });
  }

  try {
    const [freightRes, paymentRes] = await Promise.all([
      fetch(`${FREIGHT_ENGINE_URL}/ops/providers/unlock`, {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          Authorization: `Bearer ${freightAdminToken}`,
        },
        body: JSON.stringify({ password }),
        cache: "no-store",
        signal: AbortSignal.timeout(8000),
      }),
      fetch(`${PAYMENT_SERVICE_URL}/ops/providers/unlock`, {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          Authorization: `Bearer ${paymentAdminToken}`,
        },
        body: JSON.stringify({ password }),
        cache: "no-store",
        signal: AbortSignal.timeout(8000),
      }),
    ]);

    if (!freightRes.ok || !paymentRes.ok) {
      const failedRes = !freightRes.ok ? freightRes : paymentRes;
      const serviceLabel = !freightRes.ok ? "freight-engine" : "payment-service";
      const errText = await failedRes.text().catch(() => "");
      return NextResponse.json(
        { error: errText || `Unlock rejected by ${serviceLabel} (${failedRes.status}).` },
        { status: failedRes.status >= 400 && failedRes.status < 600 ? failedRes.status : 502 }
      );
    }

    const freightData = (await freightRes.json()) as UpstreamUnlockResponse;
    const paymentData = (await paymentRes.json()) as UpstreamUnlockResponse;

    if (!freightData.unlock_token || !paymentData.unlock_token) {
      return NextResponse.json({ error: "Upstream unlock response missing token." }, { status: 502 });
    }

    const nowSecs = Math.floor(Date.now() / 1000);
    const freightMaxAge = Math.max(60, freightData.expires_at_unix_secs - nowSecs);
    const paymentMaxAge = Math.max(60, paymentData.expires_at_unix_secs - nowSecs);

    const res = NextResponse.json({
      unlocked: true,
      expires_at_unix_secs: Math.min(freightData.expires_at_unix_secs, paymentData.expires_at_unix_secs),
    });

    res.cookies.set(FREIGHT_UNLOCK_COOKIE, freightData.unlock_token, cookieOptions(freightMaxAge));
    res.cookies.set(PAYMENT_UNLOCK_COOKIE, paymentData.unlock_token, cookieOptions(paymentMaxAge));
    return res;
  } catch (err) {
    return NextResponse.json(
      { error: `Failed to reach unlock services: ${err instanceof Error ? err.message : "unknown error"}` },
      { status: 502 }
    );
  }
}

export async function DELETE() {
  const res = NextResponse.json({ unlocked: false });
  res.cookies.delete(FREIGHT_UNLOCK_COOKIE);
  res.cookies.delete(PAYMENT_UNLOCK_COOKIE);
  return res;
}