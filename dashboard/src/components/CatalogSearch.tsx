"use client";

import { useState } from "react";

export interface CatalogItemDto {
  sku: string;
  name: string;
  commodity_preset: string;
  handling_class: string;
  material_type: string;
  origin_region: string;
  weight_lbs_unit: number;
  description: string;
  specs: Record<string, unknown>;
  in_stock: boolean;
  score?: number;
}

interface CatalogSearchProps {
  onSelectItem?: (item: CatalogItemDto) => void;
}

export function CatalogSearch({ onSelectItem }: CatalogSearchProps) {
  const [query, setQuery] = useState("");
  const [handlingClass, setHandlingClass] = useState<string>("");
  const [items, setItems] = useState<CatalogItemDto[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function runSearch(e: React.FormEvent) {
    e.preventDefault();
    if (!query.trim()) {
      setItems([]);
      return;
    }
    setLoading(true);
    setError(null);
    try {
      const params = new URLSearchParams({ q: query.trim(), limit: "12" });
      if (handlingClass) params.set("handling_class", handlingClass);

      const res = await fetch(`/api/search?${params.toString()}`, {
        cache: "no-store",
      });
      if (!res.ok) throw new Error(`Search failed (${res.status})`);
      const data = await res.json();
      setItems(data.items ?? []);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Search error");
    } finally {
      setLoading(false);
    }
  }

  return (
    <div className="rounded-xl border border-slate-800 bg-slate-900/70 p-4 space-y-3">
      <div className="flex items-center justify-between">
        <h3 className="text-sm font-semibold text-slate-100">
          Live Catalog Search (ParadeDB + Shared Valkey Cache)
        </h3>
        <span className="text-xs text-slate-400">NaturalStone &amp; Freight SKUs</span>
      </div>

      <form onSubmit={runSearch} className="flex flex-wrap gap-2">
        <input
          type="text"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder="Search slab, marble, granite, SKU..."
          className="flex-1 min-w-[200px] rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 text-sm text-slate-100 placeholder-slate-500 focus:border-sky-500 focus:outline-none"
        />
        <select
          value={handlingClass}
          onChange={(e) => setHandlingClass(e.target.value)}
          className="rounded-lg border border-slate-700 bg-slate-950 px-3 py-2 text-sm text-slate-200 focus:border-sky-500 focus:outline-none"
        >
          <option value="">All Handling Classes</option>
          <option value="SLAB_VERTICAL">SLAB_VERTICAL</option>
          <option value="CRATED_FRAGILE">CRATED_FRAGILE</option>
          <option value="BULK_RIGID">BULK_RIGID</option>
        </select>
        <button
          type="submit"
          disabled={loading}
          className="rounded-lg bg-sky-600 px-4 py-2 text-sm font-medium text-white hover:bg-sky-500 disabled:opacity-50"
        >
          {loading ? "Searching..." : "Search"}
        </button>
      </form>

      {error && <p className="text-xs text-rose-400">{error}</p>}

      {items.length > 0 && (
        <div className="grid gap-2 sm:grid-cols-2">
          {items.map((item) => (
            <button
              key={item.sku}
              type="button"
              onClick={() => onSelectItem?.(item)}
              className="text-left rounded-lg border border-slate-800 bg-slate-950/80 p-3 hover:border-sky-500/60 transition"
            >
              <div className="flex items-center justify-between gap-2">
                <span className="font-medium text-sm text-slate-100">{item.name}</span>
                <span className="rounded bg-slate-800 px-2 py-0.5 text-[11px] font-mono text-sky-300">
                  {item.handling_class}
                </span>
              </div>
              <p className="mt-1 text-xs text-slate-400 line-clamp-2">{item.description}</p>
              <div className="mt-2 flex items-center justify-between text-[11px] text-slate-500">
                <span>SKU: {item.sku}</span>
                <span>{item.weight_lbs_unit} lbs/unit · {item.origin_region}</span>
              </div>
            </button>
          ))}
        </div>
      )}
    </div>
  );
}