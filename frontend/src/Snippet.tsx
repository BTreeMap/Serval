import { useMemo } from "react";
import { useLocation, useMatch, useNavigate, useParams } from "react-router-dom";
import { ExternalLink, Fingerprint, Link as LinkIcon, Pencil } from "lucide-react";
import { get, type Answer } from "#kit/answers.ts";
import { Button } from "#kit/Button.tsx";
import { CopyButton, CopyItem } from "#kit/Copy.tsx";
import { Menu, MenuItem } from "#kit/Menu.tsx";
import { Note } from "#kit/Note.tsx";
import { Unroll } from "#kit/Unroll.tsx";
import { useAnswer, useStart } from "#kit/useAnswer.ts";
import { api, deliveryUrl, type SnippetSummary } from "./api";
import { useAuth } from "./auth-context";
import { Composer } from "./Composer";
import { changesFrom, type Draft } from "./lib/draft";
import { Page } from "./Page";
import { reread, snippet, type OpenSnippet } from "./sources";
import { SnippetTile } from "./SnippetTile";
import { titleOf } from "./title";
import { Versions } from "./Versions";

export function Snippet() {
    const { id = "" } = useParams<{ id: string }>();
    const editing = useMatch("/s/:id/edit") !== null;
    const answer = useAnswer(snippet(id));
    return editing ? <Editing key={id} id={id} answer={answer} /> : <Reading key={id} answer={answer} />;
}

function Reading({ answer: { value: open, error } }: { answer: Answer<OpenSnippet> }) {
    // The row that was pressed says enough for the head to stand before the first answer.
    const row = useLocation().state as SnippetSummary | null;
    const known = open?.detail ?? row;
    return (
        <Page back="/">
            {known && <Head snippet={known} text={open?.text} />}
            {error && <Note>{error}</Note>}
            {(open || !error) && (
                <Unroll ready={open !== undefined} paper={known !== null}>
                    <pre className="paper mono">{open?.text}</pre>
                </Unroll>
            )}
            {open && <Versions open={open} />}
        </Page>
    );
}

// Fresh answer only: saving over old text could undo someone's work.
function Editing({ id, answer }: { id: string; answer: Answer<OpenSnippet> }) {
    const open = useStart(answer);
    const navigate = useNavigate();
    const start = useMemo<Draft | undefined>(
        () => open && { title: open.detail.title ?? "", description: open.detail.description ?? "", content: open.text, contentType: open.detail.content_type },
        [open],
    );
    const show = () => navigate(`/s/${id}`, { replace: true });
    const save = async (draft: Draft) => {
        const change = start && changesFrom(start, draft);
        if (change) {
            await api.updateSnippet(id, change);
            await reread(id);
        }
        show();
    };
    return (
        <Page back={`/s/${id}`}>
            {!start && answer.error && <Note>{answer.error}</Note>}
            {(start || !answer.error) && (
                <Unroll ready={start !== undefined} paper>
                    {start && <Composer start={start} action="Save" onSave={save} onCancel={show} />}
                </Unroll>
            )}
        </Page>
    );
}

function Head({ snippet: known, text }: { snippet: Omit<SnippetSummary, "updated_at">; text: string | undefined }) {
    const { id } = known;
    const { me } = useAuth();
    const navigate = useNavigate();
    const url = deliveryUrl(id);
    const stranger = known.owner_id !== me?.user_id ? (known.owner_id ?? undefined) : undefined;
    return (
        <section className="head">
            <div>
                <SnippetTile snippet={known} large by={stranger} />
                <div className="grow">
                    <h1 className="cut">{titleOf(known)}</h1>
                    {known.description && <p className="soft">{known.description}</p>}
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
                    <CopyItem text={text ?? (() => get(snippet(id)).then((open) => open.text))}>Copy text</CopyItem>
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
