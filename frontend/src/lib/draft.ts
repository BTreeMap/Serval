import { PLAIN_TEXT } from "./kinds.ts";

// What the composer holds, for a new snippet and for an edit.
export interface Draft {
    readonly title: string;
    readonly description: string;
    readonly content: string;
    readonly contentType: string;
}

export const EMPTY: Draft = { title: "", description: "", content: "", contentType: PLAIN_TEXT };

/** Payload for a partial snippet update. At least one field must be present; an empty `title` or
 *  `description` clears it. */
export interface UpdateRequest {
    content?: string;
    content_type?: string;
    title?: string;
    description?: string;
}

// Only what changed is sent: sending the same text again would add a version. A text field turns every
// line ending into LF, which alone is no change.
export function changesFrom(old: Draft, next: Draft): UpdateRequest | null {
    const change: UpdateRequest = {
        ...(next.title !== old.title && { title: next.title }),
        ...(next.description !== old.description && { description: next.description }),
        ...(next.contentType !== old.contentType && { content_type: next.contentType }),
        ...(next.content !== old.content && next.content !== normalizeNewlines(old.content) && { content: next.content }),
    };
    return Object.keys(change).length ? change : null;
}

/** Coerce all carriage returns and CRLF pairs to a standard LF newline. */
export const normalizeNewlines = (text: string) => text.replace(/\r\n|\r/g, "\n");
