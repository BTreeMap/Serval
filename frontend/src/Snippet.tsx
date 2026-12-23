import { useCallback, useMemo, useRef } from "react";
import { useMatch, useNavigate, useParams } from "react-router-dom";
import { ExternalLink, Fingerprint, Link as LinkIcon, Pencil } from "lucide-react";
import { Button } from "#kit/Button.tsx";
import { CopyButton, CopyItem } from "#kit/Copy.tsx";
import { Menu, MenuItem } from "#kit/Menu.tsx";
import { Note } from "#kit/Note.tsx";
import { api, deliveryUrl, type SnippetDetail } from "./api";
import { useAuth } from "./auth-context";
import { Composer } from "./Composer";
import { changesFrom, type Draft } from "./lib/draft";
import { forget } from "./lib/recent";
import { messageOfRemote, valueOf } from "./lib/remote-data";
import { useRemoteQuery } from "./lib/useRemoteQuery";
import { Page } from "./Page";
import { loadPrefetched, prefetchKey } from "./prefetch";
import { SnippetTile } from "./SnippetTile";
import { titleOf } from "./title";
import { Versions } from "./Versions";

export function Snippet() {
    const { id = "" } = useParams<{ id: string }>();
    const key = prefetchKey.snippetDetail(id);
    // The read after an edit or a restore must not use what a hover fetched before it.
    const { state, fresh, refresh } = useRemoteQuery(key, (signal, isRevalidation) =>
        isRevalidation ? api.getSnippet(id, {}, signal) : loadPrefetched(key, () => api.getSnippet(id, {}, signal)),
    );
    // A change moves the snippet to the top of the list, so the list seen before is wrong.
    const onChanged = useCallback(() => {
        forget(prefetchKey.snippetsList());
        return refresh();
    }, [refresh]);
    const detail = valueOf(state);
    const error = messageOfRemote(state);
    return (
        <>
            {error && !detail && (
                <Page back="/">
                    <Note>{error}</Note>
                </Page>
            )}
            {detail && <Loaded key={id} detail={detail} fresh={fresh} refresh={onChanged} />}
        </>
    );
}

function Loaded({ detail, fresh, refresh }: { detail: SnippetDetail; fresh: boolean; refresh: () => Promise<void> }) {
    const { id } = detail;
    const { me } = useAuth();
    const navigate = useNavigate();
    const editing = useMatch("/s/:id/edit") !== null;
    const url = deliveryUrl(id);
    const stranger = detail.owner_id !== me?.user_id ? (detail.owner_id ?? undefined) : undefined;

    // A hash names its text for good, so each text is fetched once.
    const texts = useRef(new Map<string, Promise<string>>());
    const textOf = useCallback(
        (hash: string) => {
            const known = texts.current.get(hash);
            if (known) return known;
            const text = api.getVersion(id, hash).then((v) => v.content);
            text.catch(() => texts.current.delete(hash));
            texts.current.set(hash, text);
            return text;
        },
        [id],
    );
    const hash = detail.history[0].target_hash;
    const text = useRemoteQuery(hash, () => textOf(hash));
    const content = valueOf(text.state);
    const textError = messageOfRemote(text.state);

    const start = useMemo<Draft | null>(
        () => (content === null ? null : { title: detail.title ?? "", description: detail.description ?? "", content, contentType: detail.content_type }),
        [detail, content],
    );
    const show = () => navigate(`/s/${id}`, { replace: true });
    const save = async (draft: Draft) => {
        const change = changesFrom(start!, draft);
        if (change) {
            await api.updateSnippet(id, change);
            await refresh();
        }
        show();
    };

    if (editing) {
        return (
            <Page back={`/s/${id}`}>
                {textError && <Note>{textError}</Note>}
                {/* Saving over a remembered text could undo what someone else wrote since. */}
                {start && fresh && <Composer start={start} action="Save" onSave={save} onCancel={show} />}
            </Page>
        );
    }
    return (
        <Page back="/">
            <section className="head">
                <div>
                    <SnippetTile snippet={detail} large by={stranger} />
                    <div className="grow">
                        <h1 className="cut">{titleOf(detail)}</h1>
                        {detail.description && <p className="soft">{detail.description}</p>}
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
                        <CopyItem text={() => textOf(hash)}>Copy text</CopyItem>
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
            {textError ? <Note>{textError}</Note> : <pre className="paper mono">{content}</pre>}
            <Versions detail={detail} textOf={textOf} onRestored={refresh} />
        </Page>
    );
}
