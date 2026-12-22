import crypto from "node:crypto";
import { NextResponse } from "next/server";

const FREIGHT_URL = process.env.FREIGHT_ENGINE_URL ?? "http://127.0.0.1:3000";
const WEBHOOK_SECRET = process.env.WEBHOOK_SIGNING_SECRET ?? "dev_webhook_secret_123";

export async function POST(req: Request) {
  try {
    const rawBody = await req.text();
    const ts = Math.floor(Date.now() / 1000).toString();
    const eventId = `ui-evt-${ts}-${crypto.randomUUID().slice(0, 8)}`;

    const sigHex = crypto
      .createHmac("sha256", WEBHOOK_SECRET)
      .update(`${ts}.${rawBody}`)
      .digest("hex");

    const upstream = await fetch(`${FREIGHT_URL}/webhooks/tracking`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "x-webhook-timestamp": ts,
"x-webhook-signature": sigHex,
        "x-webhook-event-id": eventId,
      },
      body: rawBody,
      cache: "no-store",
    });

    const text = await upstream.text();
    return new NextResponse(text, {
      status: upstream.status,
      headers: {
        "Content-Type": upstream.headers.get("content-type") ?? "application/json",
      },
    });
  } catch (err) {
    return NextResponse.json({ error: String(err) }, { status: 502 });
  }
}