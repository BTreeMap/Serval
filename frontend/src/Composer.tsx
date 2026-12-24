import { useId, useMemo, useRef, useState, type FormEvent, type KeyboardEvent } from "react";
import { Button } from "#kit/Button.tsx";
import { Choice } from "#kit/Choice.tsx";
import { Note } from "#kit/Note.tsx";
import { SIZE, tooLong } from "#kit/sizes.ts";
import type { Draft } from "./lib/draft";
import { messageOf } from "./lib/errors";
import { formatCount, formatLargeSize } from "./lib/format";
import { CONTENT_TYPES, nameOf, PLAIN_TEXT } from "./lib/kinds";
import { templateCost } from "./lib/template-cost";

type Saving = { readonly tag: "idle" } | { readonly tag: "saving" } | { readonly tag: "failed"; readonly message: string };

export function Composer({ start, action, onSave, onCancel }: { start: Draft; action: string; onSave: (draft: Draft) => Promise<void>; onCancel?: () => void }) {
    const [draft, setDraft] = useState(start);
    const [saving, setSaving] = useState<Saving>({ tag: "idle" });
    const cost = useMemo(() => templateCost(draft.content), [draft.content]);
    const advice = useId();
    const set = (change: Partial<Draft>) => setDraft((d) => ({ ...d, ...change }));
    const busy = saving.tag === "saving";
    const text = useRef<HTMLTextAreaElement>(null);

    const save = async (e: FormEvent) => {
        e.preventDefault();
        if (busy) return;
        if (!draft.content) return text.current?.focus();
        const next = { ...draft, title: draft.title.trim(), description: draft.description.trim(), contentType: draft.contentType.trim() || PLAIN_TEXT };
        const message =
            tooLong("The title", next.title, SIZE.line) ??
            tooLong("The description", next.description, SIZE.note) ??
            tooLong("The content type", next.contentType, SIZE.line) ??
            tooLong("The text", next.content, SIZE.text);
        if (message) return setSaving({ tag: "failed", message });
        setSaving({ tag: "saving" });
        try {
            await onSave(next);
        } catch (error) {
            setSaving({ tag: "failed", message: messageOf(error) });
        }
    };
    const onKeyDown = (e: KeyboardEvent<HTMLFormElement>) => {
        if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) e.currentTarget.requestSubmit();
    };

    return (
        <section className="group">
            <form className="paper composer" onSubmit={save} onKeyDown={onKeyDown}>
                <input className="serif" aria-label="Title" placeholder="Title" value={draft.title} onChange={(e) => set({ title: e.target.value })} />
 {/* Appears with title: quick paste sees one field less. */}
                {(draft.title || draft.description) && (
                    <input className="soft" aria-label="Description" placeholder="Description" value={draft.description} onChange={(e) => set({ description: e.target.value })} />
                )}
                <textarea
                    ref={text}
                    className="mono"
                    aria-label="Text"
                    placeholder="Paste or write"
                    aria-describedby={cost ? advice : undefined}
                    spellCheck={false}
                    value={draft.content}
                    onChange={(e) => set({ content: e.target.value })}
                />
                <div className="line">
                    <span className="grow">
                        <ContentType value={draft.contentType} onChange={(contentType) => set({ contentType })} />
                    </span>
                    {onCancel && <Button onClick={onCancel}>Cancel</Button>}
                    <Button type="submit" kind="main" busy={busy}>
                        {action}
                    </Button>
                </div>
            </form>
            {saving.tag === "failed" && <Note>{saving.message}</Note>}
            {cost && (
                <Note tone="warn" id={advice}>
                    {`{{${cost.key}}}`} appears {formatCount(cost.count)} times. A link that fills it with 16 KB gets {formatLargeSize(cost.largestResponse)} back.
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
