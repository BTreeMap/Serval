import { api, type SnippetDetail } from "./api";
import { forget, recall, remember } from "./lib/recent";

/** A snippet and its live text. They are read as one, so that the page is laid out once. */
export interface OpenSnippet {
    readonly detail: SnippetDetail;
    readonly text: string;
}

export async function openSnippet(id: string, signal?: AbortSignal): Promise<OpenSnippet> {
    const detail = await api.getSnippet(id, {}, signal);
    return { detail, text: await textOf(id, detail.history[0].target_hash) };
}

// A hash names its text for good, so each text is read once.
export function textOf(id: string, hash: string): Promise<string> {
    const key = `text:${hash}`;
    const known = recall<Promise<string>>(key);
    if (known) return known;
    const text = api.getVersion(id, hash).then((v) => v.content);
    text.catch(() => forget(key));
    return remember(key, text);
}
