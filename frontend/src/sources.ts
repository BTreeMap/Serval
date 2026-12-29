import { answers, pages, SIZE, tooLong, type Pages, type Source } from "noiseless";
import { api, type HistoryItem, type SnippetDetail, type SnippetSummary } from "./api";
import { isUnsure, messageOf, statusOf } from "./lib/errors";
import { readFilters, writeFilters, type Filters } from "./lib/filters";

const readable = (error: unknown): never => {
    throw new Error(messageOf(error));
};

/** For every change. It may be saved though no answer came: then page reads again what it changes. */
export const changing = <T>(request: Promise<T>): Promise<T> =>
    request.catch((error: unknown) => {
        if (isUnsure(error)) ["snippets", "snippet"].forEach(answers.changed);
        throw error;
    });

const byId = (snippet: SnippetSummary) => snippet.id;

const listPage = async ({ q, by }: Filters, cursor?: string, signal?: AbortSignal): Promise<Pages<SnippetSummary>> => {
    const { snippets, next_cursor } = await api.listSnippets({ q, owner_id: by, cursor }, signal).catch(readable);
    return { items: snippets, next: next_cursor };
};

export const snippets = (filters: Filters): Source<Pages<SnippetSummary>> => ({
    key: `snippets:${writeFilters(filters)}`,
    read: async (signal) => {
        const problem = tooLong(filters.q, SIZE.line);
        if (problem) throw new Error(problem);
        return listPage(filters, undefined, signal);
    },
    join: (before, now) => pages.renew(before, now, byId),
});

export async function moreSnippets(filters: Filters, next: string): Promise<void> {
    const page = await listPage(filters, next);
    answers.extend(snippets(filters), (list) => pages.append(list, next, page, byId));
}

// Hash names its text forever.
export const text = (id: string, hash: string): Source<string> => ({
    key: `text:${hash}`,
    read: (signal) => api.getVersion(id, hash, signal).then((version) => version.content, readable),
    lasting: true,
});

export const MISSING = "This snippet does not exist";

// One source, so page is laid out once.
export interface OpenSnippet {
    readonly detail: SnippetDetail;
    readonly versions: Pages<HistoryItem>;
    readonly text: string;
}

const byNumber = (version: HistoryItem) => String(version.version_number);

// 400: nothing has such an ID.
const isMissing = (e: unknown) => statusOf(e) === 404 || statusOf(e) === 400;

/** `null`: there is no such snippet. */
export const snippet = (id: string): Source<OpenSnippet | null> => ({
    key: `snippet:${id}`,
    read: async (signal) => {
        const detail = await api.getSnippet(id, {}, signal).catch((e: unknown) => (isMissing(e) ? null : readable(e)));
        if (!detail) return null;
        const versions = { items: detail.history, next: detail.history_next_cursor };
        return { detail, versions, text: await answers.get(text(id, detail.history[0].target_hash)) };
    },
    join: (before, now) => before && now && { ...now, versions: pages.renew(before.versions, now.versions, byNumber) },
});

export const textOf = (id: string): Promise<string> => answers.get(snippet(id)).then((open) => open?.text ?? Promise.reject(new Error(MISSING)));

export async function moreVersions(id: string, next: string): Promise<void> {
    const { history, next_cursor } = await api.listSnippetHistory(id, { cursor: next }).catch(readable);
    const page = { items: history, next: next_cursor };
    answers.extend(snippet(id), (open) => open && { ...open, versions: pages.append(open.versions, next, page, byNumber) });
}

export function sourcesOf({ pathname, search }: { pathname: string; search: string }): readonly Source<unknown>[] {
    const [, page, id] = pathname.split("/");
    if (page === "s" && id) return [snippet(id)];
    return page ? [] : [snippets(readFilters(search))];
}

// Lists too: snippet moved to their top.
export async function reread(id: string): Promise<void> {
    answers.changed("snippets");
    await answers.again(snippet(id)).catch(() => {});
}
