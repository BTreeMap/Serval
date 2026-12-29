import { PLAIN_TEXT } from "./kinds.ts";

export interface Draft {
    readonly title: string;
    readonly description: string;
    readonly content: string;
    readonly contentType: string;
}

export const EMPTY: Draft = { title: "", description: "", content: "", contentType: PLAIN_TEXT };

/** Empty `title` or `description` clears it. */
export interface UpdateRequest {
    content?: string;
    content_type?: string;
    title?: string;
    description?: string;
}

// Only what was changed: else form undoes what somebody saved meanwhile. Text field turns CRLF into LF: alone no change.
export function changesFrom(old: Draft, next: Draft): UpdateRequest | null {
    const change: UpdateRequest = {
        ...(next.title !== old.title && { title: next.title }),
        ...(next.description !== old.description && { description: next.description }),
        ...(next.contentType !== old.contentType && { content_type: next.contentType }),
        ...(next.content !== old.content && next.content !== normalizeNewlines(old.content) && { content: next.content }),
    };
    return Object.keys(change).length ? change : null;
}

const normalizeNewlines = (text: string) => text.replace(/\r\n|\r/g, "\n");
