import { NextRequest, NextResponse } from "next/server";

const FREIGHT_API_URL = process.env.FREIGHT_ENGINE_URL ?? "http://127.0.0.1:3000";

export async function GET(req: NextRequest) {
  const { searchParams } = new URL(req.url);
  const q = searchParams.get("q")?.trim() ?? "";
  const handlingClass = searchParams.get("handling_class");
  const limit = searchParams.get("limit") ?? "20";

  if (!q) {
    return NextResponse.json({ items: [] }, { headers: { "Cache-Control": "no-store" } });
  }

  const upstreamUrl = new URL(`${FREIGHT_API_URL}/catalog/search`);
  upstreamUrl.searchParams.set("q", q);
  if (handlingClass) upstreamUrl.searchParams.set("handling_class", handlingClass);
  upstreamUrl.searchParams.set("limit", limit);

  const res = await fetch(upstreamUrl.toString(), {
    method: "GET",
    cache: "no-store",
  });

  const data = await res.json();
  return NextResponse.json(data, {
    status: res.status,
    headers: { "Cache-Control": "no-store" },
  });
}