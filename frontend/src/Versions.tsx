import { memo, useState } from "react";
import { Eye, EyeOff, Link as LinkIcon, Undo2 } from "lucide-react";
import {
    answers,
    CopyMenuItem,
    day,
    IconButton,
    InPlace,
    Menu,
    MenuItem,
    More,
    Patches,
    Slip,
    Unread,
    Unroll,
    useAction,
    useAnswer,
    UserId,
    type Source,
} from "noiseless";
import { api, deliveryUrl, type HistoryItem } from "./api";
import { useAuth } from "./auth-context";
import { serval } from "./emblem";
import { messageOf } from "./lib/errors";
import { moreVersions, reread, text, type OpenSnippet } from "./sources";

export function Versions({ open: { detail, versions } }: { open: OpenSnippet }) {
    const { id } = detail;
    const live = detail.history[0].target_hash;
    return (
        <section className="group">
            <h2>Versions</h2>
            <ol>
                {versions.items.map((v) => (
                    <Version key={v.version_number} id={id} version={v} live={v.target_hash === live} />
                ))}
            </ol>
            <More next={versions.next} read={(next) => moreVersions(id, next)} />
        </section>
    );
}

const Version = memo(function Version({ id, version: v, live }: { id: string; version: HistoryItem; live: boolean }) {
    const { busy, error, run } = useAction(messageOf);
    const { me } = useAuth();
    const [shown, setShown] = useState(false);
    const source = text(id, v.target_hash);
    const restore = async () => {
        await api.restoreVersion(id, v.target_hash);
        await reread(id);
    };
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
                        <InPlace error={error}>
                            <span className="soft small">
                                Version {v.version_number}
                                {by && <> by <UserId id={by} /></>}
                            </span>
                        </InPlace>
                    </div>
                    <span className="ends">
                        {!live && <IconButton label={`Restore version ${v.version_number}`} icon={Undo2} busy={busy} onClick={() => run(restore)} />}
                        <Menu onOpen={() => answers.ahead(source)}>
                            <MenuItem icon={shown ? EyeOff : Eye} onSelect={() => setShown(!shown)}>
                                {shown ? "Hide text" : "Show text"}
                            </MenuItem>
                            <CopyMenuItem text={() => answers.get(source)}>Copy text</CopyMenuItem>
                            <CopyMenuItem text={deliveryUrl(v.target_hash)} icon={LinkIcon}>
                                Copy link
                            </CopyMenuItem>
                        </Menu>
                    </span>
                </div>
                {shown && <Text source={source} />}
            </div>
        </li>
    );
});

function Text({ source }: { source: Source<string> }) {
    const answer = useAnswer(source);
    const { value } = answer;
    if (answer.tag === "failed") {
        return (
            <Unread emblem={serval} busy={answer.busy}>
                {answer.error}
            </Unread>
        );
    }
    return (
        <Unroll ready={value !== undefined} paper>
            <pre className="paper mono">{value}</pre>
        </Unroll>
    );
}
