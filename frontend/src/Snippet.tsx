import { useCallback, useMemo, useState } from "react";
import { useLocation, useMatch, useNavigate, useParams } from "react-router-dom";
import { ExternalLink, Fingerprint, Link as LinkIcon, Pencil } from "lucide-react";
import { Button } from "#kit/Button.tsx";
import { CopyButton, CopyItem } from "#kit/Copy.tsx";
import { Menu, MenuItem } from "#kit/Menu.tsx";
import { Note } from "#kit/Note.tsx";
import { api, deliveryUrl, type SnippetSummary } from "./api";
import { useAuth } from "./auth-context";
import { Composer } from "./Composer";
import { changesFrom, type Draft } from "./lib/draft";
import { forget } from "./lib/recent";
import { messageOfRemote, valueOf } from "./lib/remote-data";
import { useRemoteQuery } from "./lib/useRemoteQuery";
import { openSnippet, type OpenSnippet } from "./open-snippet";
import { Page } from "./Page";
import { loadPrefetched, prefetchKey } from "./prefetch";
import { SnippetTile } from "./SnippetTile";
import { titleOf } from "./title";
import { Versions } from "./Versions";

export function Snippet() {
    const { id = "" } = useParams<{ id: string }>();
    const editing = useMatch("/s/:id/edit") !== null;
    const key = prefetchKey.snippet(id);
    // The read after an edit or a restore must not use what a hover fetched before it.
    const { state, fresh, refresh } = useRemoteQuery(key, (signal, isRevalidation) =>
        isRevalidation ? openSnippet(id, signal) : loadPrefetched(key, () => openSnippet(id, signal)),
    );
    // A change moves the snippet to the top of the list, so the list seen before is wrong.
    const onChanged = useCallback(() => {
        forget(prefetchKey.snippetsList());
        return refresh();
    }, [refresh]);

    const open = valueOf(state);
    const error = messageOfRemote(state);
    // The row that was pressed says enough for the head to stand before the first answer.
    const row = useLocation().state as SnippetSummary | null;
    const known = open?.detail ?? row;

    if (editing) {
        return (
            <Page back={`/s/${id}`}>
                {error && <Note>{error}</Note>}
                {open && fresh ? <Edit key={id} open={open} onChanged={onChanged} /> : !error && <Waiting />}
            </Page>
        );
    }
    return (
        <Page back="/">
            {known && <Head snippet={known} text={open?.text} />}
            {error && <Note>{error}</Note>}
            {(open || (known && !error)) && <Body key={id} open={open} onChanged={onChanged} />}
        </Page>
    );
}

// Starts only from a fresh read: saving over a remembered text could undo what someone else wrote since.
function Edit({ open: { detail, text }, onChanged }: { open: OpenSnippet; onChanged: () => Promise<void> }) {
    const navigate = useNavigate();
    const start = useMemo<Draft>(() => ({ title: detail.title ?? "", description: detail.description ?? "", content: text, contentType: detail.content_type }), [detail, text]);
    const show = () => navigate(`/s/${detail.id}`, { replace: true });
    const save = async (draft: Draft) => {
        const change = changesFrom(start, draft);
        if (change) {
            await api.updateSnippet(detail.id, change);
            await onChanged();
        }
        show();
    };
    return <Composer start={start} action="Save" onSave={save} onCancel={show} />;
}

function Head({ snippet, text }: { snippet: Omit<SnippetSummary, "updated_at">; text: string | undefined }) {
    const { id } = snippet;
    const { me } = useAuth();
    const navigate = useNavigate();
    const url = deliveryUrl(id);
    const stranger = snippet.owner_id !== me?.user_id ? (snippet.owner_id ?? undefined) : undefined;
    return (
        <section className="head">
            <div>
                <SnippetTile snippet={snippet} large by={stranger} />
                <div className="grow">
                    <h1 className="cut">{titleOf(snippet)}</h1>
                    {snippet.description && <p className="soft">{snippet.description}</p>}
                </div>
            </div>
            <div className="line">
                <CopyButton text={url} icon={LinkIcon}>
                    Copy link
                </CopyButton>
                <Button icon={Pencil} onClick={() => navigate(`/s/${id}/edit`)}>
                    Edit
                </Button>
                <Menu ring>
                    <CopyItem text={text ?? (() => openSnippet(id).then((s) => s.text))}>Copy text</CopyItem>
                    <MenuItem icon={ExternalLink} href={url}>
                        Open
                    </MenuItem>
                    {stranger && (
                        <CopyItem text={stranger} icon={Fingerprint}>
                            Copy user ID
                        </CopyItem>
                    )}
                </Menu>
            </div>
        </section>
    );
}

const Waiting = () => (
    <div className="paper mono" role="status" aria-label="Loading">
        <i className="caret" />
    </div>
);

// Nothing stands below a sheet of unknown height. It lies there from the press, one line high.
// Its text unrolls it, and the versions come out from under it. A text that is there already just shows.
function Body({ open, onChanged }: { open: OpenSnippet | null; onChanged: () => Promise<void> }) {
    const [waited] = useState(open === null);
    if (!open) return <Waiting />;
    return (
        <>
            <div className={waited ? "unroll" : undefined}>
                <pre className="paper mono">{open.text}</pre>
            </div>
            <div className={waited ? "follow" : undefined}>
                <Versions detail={open.detail} onRestored={onChanged} />
            </div>
        </>
    );
}
