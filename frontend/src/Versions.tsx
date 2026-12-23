import { memo, useCallback, useMemo, useState } from "react";
import { Eye, EyeOff, Link as LinkIcon, Undo2 } from "lucide-react";
import { Button, IconButton } from "#kit/Button.tsx";
import { CopyItem, Slip, UserId } from "#kit/Copy.tsx";
import { Menu, MenuItem } from "#kit/Menu.tsx";
import { Note } from "#kit/Note.tsx";
import { Patches } from "#kit/Tile.tsx";
import { day } from "#kit/words.ts";
import { api, deliveryUrl, type HistoryItem, type SnippetDetail } from "./api";
import { useAuth } from "./auth-context";
import { messageOf } from "./lib/errors";
import type { Page } from "./lib/pagination";
import { useCursorPager } from "./lib/useCursorPager";

type TextOf = (hash: string) => Promise<string>;

// Newest first. A restore adds a version, so the snippet is read again and this list starts over.
export function Versions({ detail, textOf, onRestored }: { detail: SnippetDetail; textOf: TextOf; onRestored: () => Promise<void> }) {
    const { id } = detail;
    const live = detail.history[0].target_hash;
    const first = useMemo<Page<HistoryItem>>(() => ({ items: detail.history, nextCursor: detail.history_next_cursor }), [detail]);
    const pager = useCursorPager(
        first,
        useCallback((cursor: string, signal: AbortSignal) => api.listSnippetHistory(id, { cursor }, signal).then((r) => ({ items: r.history, nextCursor: r.next_cursor })), [id]),
    );
    const [restoring, setRestoring] = useState<number | null>(null);
    const [error, setError] = useState<string | null>(null);

    const restore = useCallback(
        async (version: HistoryItem) => {
            setError(null);
            setRestoring(version.version_number);
            try {
                await api.restoreVersion(id, version.target_hash);
                await onRestored();
            } catch (e) {
                setError(messageOf(e));
            } finally {
                setRestoring(null);
            }
        },
        [id, onRestored],
    );

    const problem = error ?? (pager.more.tag === "failed" ? pager.more.message : null);
    return (
        <section className="group">
            <h2>Versions</h2>
            {problem && <Note>{problem}</Note>}
            <ol>
                {pager.items.map((v) => (
                    <Version key={v.version_number} version={v} live={v.target_hash === live} textOf={textOf} busy={restoring === v.version_number} onRestore={restore} onError={setError} />
                ))}
            </ol>
            {pager.nextCursor && (
                <div className="line center">
                    <Button busy={pager.more.tag === "loading"} onClick={pager.loadMore}>
                        Show more
                    </Button>
                </div>
            )}
        </section>
    );
}

const Version = memo(function Version({ version: v, live, textOf, busy, onRestore, onError }: { version: HistoryItem; live: boolean; textOf: TextOf; busy: boolean; onRestore: (v: HistoryItem) => void; onError: (message: string) => void }) {
    const { me } = useAuth();
    const [text, setText] = useState<string | null>(null);
    const show = () => void textOf(v.target_hash).then(setText, (e: unknown) => onError(messageOf(e)));
    const by = v.editor_id === me?.user_id ? undefined : v.editor_id;

    return (
        <li className="time">
            <Patches id={v.target_hash} by={by} />
            <div className="grow">
                <div className="line top">
                    <div className="grow">
                        <div className="line">
                            <Slip text={v.target_hash} what="hash" />
                            <span className="soft small">{day(Date.parse(v.changed_at))}</span>
                        </div>
                        <p className="soft small">
                            Version {v.version_number}
                            {by && <> by <UserId id={by} /></>}
                        </p>
                    </div>
                    <span className="ends">
                        {!live && <IconButton label={`Restore version ${v.version_number}`} icon={Undo2} busy={busy} onClick={() => onRestore(v)} />}
                        <Menu>
                            {text === null ? (
                                <MenuItem icon={Eye} onSelect={show}>
                                    Show text
                                </MenuItem>
                            ) : (
                                <MenuItem icon={EyeOff} onSelect={() => setText(null)}>
                                    Hide text
                                </MenuItem>
                            )}
                            <CopyItem text={() => textOf(v.target_hash)}>Copy text</CopyItem>
                            <CopyItem text={deliveryUrl(v.target_hash)} icon={LinkIcon}>
                                Copy link
                            </CopyItem>
                        </Menu>
                    </span>
                </div>
                {text !== null && <pre className="paper mono">{text}</pre>}
            </div>
        </li>
    );
});
