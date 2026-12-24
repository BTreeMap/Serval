import { useId, useMemo, useRef, useState, type FormEvent, type KeyboardEvent } from "react";
import { Button } from "#kit/Button.tsx";
import { Choice } from "#kit/Choice.tsx";
import { InPlace } from "#kit/InPlace.tsx";
import { Invalid } from "#kit/invalid.ts";
import { Note } from "#kit/Note.tsx";
import { SIZE, tooLong } from "#kit/sizes.ts";
import { useAction } from "#kit/useAction.ts";
import type { Draft } from "./lib/draft";
import { messageOf } from "./lib/errors";
import { formatCount, formatLargeSize } from "./lib/format";
import { CONTENT_TYPES, nameOf, PLAIN_TEXT } from "./lib/kinds";
import { templateCost } from "./lib/template-cost";

export function Composer({ start, action, onSave, onCancel }: { start: Draft; action: string; onSave: (draft: Draft) => Promise<void>; onCancel?: () => void }) {
    const [draft, setDraft] = useState(start);
    const { busy, error, errorAt, run, clear } = useAction(messageOf);
    const cost = useMemo(() => templateCost(draft.content), [draft.content]);
    const advice = useId();
    const set = (change: Partial<Draft>) => setDraft((d) => ({ ...d, ...change }));
    const text = useRef<HTMLTextAreaElement>(null);

    const save = (e: FormEvent) => {
        e.preventDefault();
        if (busy) return;
        if (!draft.content) return text.current?.focus();
        const next = { ...draft, title: draft.title.trim(), description: draft.description.trim(), contentType: draft.contentType.trim() || PLAIN_TEXT };
        void run(async () => {
            for (const [field, what, value, most] of [
                ["title", "The title", next.title, SIZE.line],
                ["description", "The description", next.description, SIZE.note],
                ["type", "The content type", next.contentType, SIZE.line],
                ["type", "The text", next.content, SIZE.text],
            ] as const) {
                const problem = tooLong(what, value, most);
                if (problem) throw new Invalid(field, problem);
            }
            await onSave(next);
        });
    };
    const onKeyDown = (e: KeyboardEvent<HTMLFormElement>) => {
        if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) e.currentTarget.requestSubmit();
    };

    return (
        <section className="group">
            <form className="paper composer" onSubmit={save} onChange={clear} onKeyDown={onKeyDown}>
                <InPlace error={errorAt("title")}>
                    <input className="serif" aria-label="Title" placeholder="Title" aria-invalid={Boolean(errorAt("title"))} value={draft.title} onChange={(e) => set({ title: e.target.value })} />
                </InPlace>
                {/* Appears with title: quick paste sees one field less. */}
                {(draft.title || draft.description) && (
                    <InPlace error={errorAt("description")}>
                        <input className="soft" aria-label="Description" placeholder="Description" aria-invalid={Boolean(errorAt("description"))} value={draft.description} onChange={(e) => set({ description: e.target.value })} />
                    </InPlace>
                )}
                <textarea
                    ref={text}
                    className="mono"
                    aria-label="Text"
                    placeholder="Paste or write"
                    aria-describedby={cost ? advice : undefined}
                    aria-invalid={Boolean(error)}
                    spellCheck={false}
                    value={draft.content}
                    onChange={(e) => set({ content: e.target.value })}
                />
                <div className="line">
                    <div className="grow">
                        <InPlace error={errorAt("type") ?? error}>
                            <ContentType value={draft.contentType} onChange={(contentType) => set({ contentType })} />
                        </InPlace>
                    </div>
                    {onCancel && <Button onClick={onCancel}>Cancel</Button>}
                    <Button type="submit" kind="main" busy={busy}>
                        {action}
                    </Button>
                </div>
            </form>
            {cost && (
                <Note tone="warn" id={advice}>
                    {`{{${cost.key}}}`} appears {formatCount(cost.count)} times. A 16 KB value makes the response {formatLargeSize(cost.largestResponse)}.
                </Note>
            )}
        </section>
    );
}

const OTHER = "other";

function ContentType({ value, onChange }: { value: string; onChange: (type: string) => void }) {
    const [typing, setTyping] = useState(false);
    if (typing) {
        return (
            <span className="chip">
                <input aria-label="Content type" placeholder="text/x-rust" autoFocus autoCapitalize="none" spellCheck={false} value={value} onChange={(e) => onChange(e.target.value)} onBlur={() => setTyping(false)} />
            </span>
        );
    }
    const listed = CONTENT_TYPES.some(({ type }) => type === value);
    return (
        <Choice
            label="Content type"
            shown={nameOf(value)}
            value={value}
            onChange={(e) => {
                if (e.target.value !== OTHER) return onChange(e.target.value);
                onChange("");
                setTyping(true);
            }}
        >
            {!listed && <option value={value}>{value}</option>}
            {CONTENT_TYPES.map(({ type, name }) => (
                <option key={type} value={type}>
                    {name}
                </option>
            ))}
            <option value={OTHER}>Other…</option>
        </Choice>
    );
}
