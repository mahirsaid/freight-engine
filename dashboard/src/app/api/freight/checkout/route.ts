import { NextResponse } from "next/server";

const FREIGHT_URL = process.env.FREIGHT_ENGINE_URL ?? "http://127.0.0.1:3000";

export async function POST(req: Request) {
  try {
    const body = await req.text();
    const upstream = await fetch(`${FREIGHT_URL}/shipments/checkout`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body,
      cache: "no-store",
    });
    const text = await upstream.text();
    return new NextResponse(text, {
      status: upstream.status,
      headers: { "Content-Type": upstream.headers.get("content-type") ?? "application/json" },
    });
  } catch (err) {
    return NextResponse.json({ error: String(err) }, { status: 502 });
  }
}