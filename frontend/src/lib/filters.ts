// What list shows. Address holds it, so Back, reload and bookmark keep it.
export interface Filters {
    // In title or id.
    readonly q: string;
    // User id.
    readonly by?: string;
}

export const NO_FILTERS: Filters = { q: "" };

export function readFilters(search: string): Filters {
    const params = new URLSearchParams(search);
    return { q: params.get("q")?.trim() ?? "", by: params.get("by") || undefined };
}

export function writeFilters({ q, by }: Filters): string {
    const params = new URLSearchParams();
    if (q) params.set("q", q);
    if (by) params.set("by", by);
    return params.toString();
}

export const isFiltered = ({ q, by }: Filters): boolean => q !== "" || by !== undefined;
