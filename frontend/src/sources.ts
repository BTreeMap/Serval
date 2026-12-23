import { again, changed, extend, get, type Source } from "#kit/answers.ts";
import { append, renew, type Pages } from "#kit/pages.ts";
import { api, type HistoryItem, type SnippetDetail, type SnippetSummary } from "./api";
import { messageOf } from "./lib/errors";

// All that screens read. Failures: messages for people.
const readable = (error: unknown): never => {
    throw new Error(messageOf(error));
};

const byId = (snippet: SnippetSummary) => snippet.id;

const listPage = async (cursor?: string, signal?: AbortSignal): Promise<Pages<SnippetSummary>> => {
    const { snippets, next_cursor } = await api.listSnippets({ cursor }, signal).catch(readable);
    return { items: snippets, next: next_cursor };
};

export const snippets: Source<Pages<SnippetSummary>> = {
    key: "snippets",
    read: (signal) => listPage(undefined, signal),
    join: (before, now) => renew(before, now, byId),
};

export async function moreSnippets(next: string): Promise<void> {
    const page = await listPage(next);
    extend(snippets, (list) => append(list, next, page, byId));
}

// Hash names its text forever.
export const text = (id: string, hash: string): Source<string> => ({
    key: `text:${hash}`,
    read: (signal) => api.getVersion(id, hash, signal).then((version) => version.content, readable),
    lasting: true,
});

// Snippet with its live text, as one: page is laid out once.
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

// What page at this address needs.
export function sourcesOf(path: string): readonly Source<unknown>[] {
    const [, page, id] = path.split("/");
    if (page === "s" && id) return [snippet(id)];
    return page ? [] : [snippets];
}

// After a change. List too: snippet moved to its top. If it fails, page says so.
export async function reread(id: string): Promise<void> {
    changed(snippets.key);
    await again(snippet(id)).catch(() => {});
}
