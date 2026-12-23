import { memo, useCallback, useState } from "react";
import { Eye, EyeOff, Link as LinkIcon, Undo2 } from "lucide-react";
import { ahead, get, type Source } from "#kit/answers.ts";
import { IconButton } from "#kit/Button.tsx";
import { CopyItem, Slip, UserId } from "#kit/Copy.tsx";
import { Menu, MenuItem } from "#kit/Menu.tsx";
import { More } from "#kit/More.tsx";
import { Note } from "#kit/Note.tsx";
import { Patches } from "#kit/Tile.tsx";
import { Unroll } from "#kit/Unroll.tsx";
import { useAnswer } from "#kit/useAnswer.ts";
import { day } from "#kit/words.ts";
import { api, deliveryUrl, type HistoryItem } from "./api";
import { useAuth } from "./auth-context";
import { messageOf } from "./lib/errors";
import { moreVersions, reread, text, type OpenSnippet } from "./sources";

// Newest first. Restore adds a version.
export function Versions({ open: { detail, versions } }: { open: OpenSnippet }) {
    const { id } = detail;
    const live = detail.history[0].target_hash;
    const [restoring, setRestoring] = useState<number | null>(null);
    const [error, setError] = useState<string | null>(null);

    const restore = useCallback(
        async (version: HistoryItem) => {
            setError(null);
            setRestoring(version.version_number);
            try {
                await api.restoreVersion(id, version.target_hash);
                await reread(id);
            } catch (e) {
                setError(messageOf(e));
            } finally {
                setRestoring(null);
            }
        },
        [id],
    );

    return (
        <section className="group">
            <h2>Versions</h2>
            {error && <Note>{error}</Note>}
            <ol>
                {versions.items.map((v) => (
                    <Version key={v.version_number} id={id} version={v} live={v.target_hash === live} busy={restoring === v.version_number} onRestore={restore} />
                ))}
            </ol>
            <More next={versions.next} read={(next) => moreVersions(id, next)} />
        </section>
    );
}

const Version = memo(function Version({ id, version: v, live, busy, onRestore }: { id: string; version: HistoryItem; live: boolean; busy: boolean; onRestore: (v: HistoryItem) => void }) {
    const { me } = useAuth();
    const [shown, setShown] = useState(false);
    const source = text(id, v.target_hash);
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
                        <Menu onOpen={() => ahead(source)}>
                            <MenuItem icon={shown ? EyeOff : Eye} onSelect={() => setShown(!shown)}>
                                {shown ? "Hide text" : "Show text"}
                            </MenuItem>
                            <CopyItem text={() => get(source)}>Copy text</CopyItem>
                            <CopyItem text={deliveryUrl(v.target_hash)} icon={LinkIcon}>
                                Copy link
                            </CopyItem>
                        </Menu>
                    </span>
                </div>
                {shown && <Text source={source} />}
            </div>
        </li>
    );
});

function Text({ source }: { source: Source<string> }) {
    const { value, error } = useAnswer(source);
    if (error) return <Note>{error}</Note>;
    return (
        <Unroll ready={value !== undefined} paper>
            <pre className="paper mono">{value}</pre>
        </Unroll>
    );
}
