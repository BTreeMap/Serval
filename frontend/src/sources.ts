import { again, changed, extend, get, type Source } from "#kit/answers.ts";
import { append, renew, type Pages } from "#kit/pages.ts";
import { SIZE, tooLong } from "#kit/sizes.ts";
import { api, type HistoryItem, type SnippetDetail, type SnippetSummary } from "./api";
import { messageOf } from "./lib/errors";
import { readFilters, writeFilters, type Filters } from "./lib/filters";

const readable = (error: unknown): never => {
    throw new Error(messageOf(error));
};

const byId = (snippet: SnippetSummary) => snippet.id;

const listPage = async ({ q, by }: Filters, cursor?: string, signal?: AbortSignal): Promise<Pages<SnippetSummary>> => {
    const { snippets, next_cursor } = await api.listSnippets({ q, owner_id: by, cursor }, signal).catch(readable);
    return { items: snippets, next: next_cursor };
};

export const snippets = (filters: Filters): Source<Pages<SnippetSummary>> => ({
    key: `snippets:${writeFilters(filters)}`,
    read: async (signal) => {
        const problem = tooLong("The search", filters.q, SIZE.line);
        if (problem) throw new Error(problem);
        return listPage(filters, undefined, signal);
    },
    join: (before, now) => renew(before, now, byId),
});

export async function moreSnippets(filters: Filters, next: string): Promise<void> {
    const page = await listPage(filters, next);
    extend(snippets(filters), (list) => append(list, next, page, byId));
}

// Hash names its text forever.
export const text = (id: string, hash: string): Source<string> => ({
    key: `text:${hash}`,
    read: (signal) => api.getVersion(id, hash, signal).then((version) => version.content, readable),
    lasting: true,
});

// One source, so page is laid out once.
export interface OpenSnippet {
    readonly detail: SnippetDetail;
    readonly versions: Pages<HistoryItem>;
    readonly text: string;
}

const byNumber = (version: HistoryItem) => String(version.version_number);

export const snippet = (id: string): Source<OpenSnippet> => ({
    key: `snippet:${id}`,
    read: async (signal) => {
        const detail = await api.getSnippet(id, {}, signal).catch(readable);
        const versions = { items: detail.history, next: detail.history_next_cursor };
        return { detail, versions, text: await get(text(id, detail.history[0].target_hash)) };
    },
    join: (before, now) => ({ ...now, versions: renew(before.versions, now.versions, byNumber) }),
});

export async function moreVersions(id: string, next: string): Promise<void> {
    const { history, next_cursor } = await api.listSnippetHistory(id, { cursor: next }).catch(readable);
    const page = { items: history, next: next_cursor };
    extend(snippet(id), (open) => ({ ...open, versions: append(open.versions, next, page, byNumber) }));
}

export function sourcesOf({ pathname, search }: { pathname: string; search: string }): readonly Source<unknown>[] {
    const [, page, id] = pathname.split("/");
    if (page === "s" && id) return [snippet(id)];
    return page ? [] : [snippets(readFilters(search))];
}

// Lists too: snippet moved to their top.
export async function reread(id: string): Promise<void> {
    changed("snippets");
    await again(snippet(id)).catch(() => {});
}
