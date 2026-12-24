import { useMemo } from "react";
import { useLocation, useMatch, useNavigate, useParams } from "react-router-dom";
import { ExternalLink, Link as LinkIcon, Pencil } from "lucide-react";
import { Empty } from "#kit/Animal.tsx";
import type { Answer } from "#kit/answers.ts";
import { Button } from "#kit/Button.tsx";
import { CopyButton, CopyItem } from "#kit/Copy.tsx";
import { InPlace } from "#kit/InPlace.tsx";
import { Menu, MenuItem } from "#kit/Menu.tsx";
import { Unread } from "#kit/Unread.tsx";
import { Unroll } from "#kit/Unroll.tsx";
import { useAnswer, useStart } from "#kit/useAnswer.ts";
import { UserItems } from "#kit/Whose.tsx";
import { api, deliveryUrl, type SnippetResponse, type SnippetSummary } from "./api";
import { useStranger } from "./auth-context";
import { Composer } from "./Composer";
import { serval } from "./face";
import { changesFrom, type Draft } from "./lib/draft";
import { NO_FILTERS, writeFilters } from "./lib/filters";
import { Page } from "./Page";
import { MISSING, reread, snippet, textOf, type OpenSnippet } from "./sources";
import { SnippetTile } from "./SnippetTile";
import { titleOf } from "./title";
import { Versions } from "./Versions";

// Router state: where Back leads, and pressed row.
export interface SnippetState {
    readonly list: string;
    readonly snippet: SnippetSummary;
}

export function Snippet() {
    const { id = "" } = useParams<{ id: string }>();
    const editing = useMatch("/s/:id/edit") !== null;
    const from = useLocation().state as SnippetState | null;
    const answer = useAnswer(snippet(id));
    if (answer.value === null) {
        return (
            <Page back={`/${from?.list ?? ""}`}>
                <Empty face={serval}>{MISSING}</Empty>
            </Page>
        );
    }
    return editing ? <Editing key={id} id={id} from={from} answer={answer as Answer<OpenSnippet>} /> : <Reading key={id} from={from} answer={answer as Answer<OpenSnippet>} />;
}

function Reading({ from, answer }: { from: SnippetState | null; answer: Answer<OpenSnippet> }) {
    const { value: open } = answer;
    // Pressed row is enough for head, before first answer.
    const known = open?.detail ?? from?.snippet;
    return (
        <Page back={`/${from?.list ?? ""}`}>
            {known && <Head snippet={known} from={from} text={open?.text} error={open && answer.error} />}
            {answer.tag === "failed" ? (
                <Lost answer={answer} />
            ) : (
                <Unroll ready={open !== undefined} paper={known !== undefined}>
                    <pre className="paper mono">{open?.text}</pre>
                </Unroll>
            )}
            {open && <Versions open={open} />}
        </Page>
    );
}

const Lost = ({ answer }: { answer: { error: string; busy: boolean } }) => (
    <Unread face={serval} busy={answer.busy}>
        {answer.error}
    </Unread>
);

// Fresh answer only: saving over old text could undo someone's work.
function Editing({ id, from, answer }: { id: string; from: SnippetState | null; answer: Answer<OpenSnippet> }) {
    const open = useStart(answer);
    const navigate = useNavigate();
    const start = useMemo<Draft | undefined>(
        () => open && { title: open.detail.title ?? "", description: open.detail.description ?? "", content: open.text, contentType: open.detail.content_type },
        [open],
    );
    const show = () => navigate(`/s/${id}`, { replace: true, state: from });
    const save = async (draft: Draft) => {
        const change = start && changesFrom(start, draft);
        if (change) {
            await api.updateSnippet(id, change);
            await reread(id);
        }
        show();
    };
    return (
        <Page back={`/s/${id}`} state={from}>
            {!start && answer.tag === "failed" ? (
                <Lost answer={answer} />
            ) : (
                <Unroll ready={start !== undefined} paper>
                    {start && <Composer start={start} action="Save" onSave={save} onCancel={show} />}
                </Unroll>
            )}
        </Page>
    );
}

function Head({ snippet: known, from, text, error }: { snippet: SnippetResponse; from: SnippetState | null; text: string | undefined; error: string | undefined }) {
    const { id } = known;
    const navigate = useNavigate();
    const url = deliveryUrl(id);
    return (
        <section className="head">
            <div>
                <SnippetTile snippet={known} large />
                <div className="grow">
                    <h1 className="cut">{titleOf(known)}</h1>
                    <InPlace error={error}>{known.description && <span className="soft">{known.description}</span>}</InPlace>
                </div>
            </div>
            <div className="line">
                <CopyButton text={url} icon={LinkIcon}>
                    Copy link
                </CopyButton>
                <Button icon={Pencil} onClick={() => navigate(`/s/${id}/edit`, { state: from })}>
                    Edit
                </Button>
                <Menu ring>
                    <OwnerItems snippet={known} />
                    <CopyItem text={text ?? (() => textOf(id))}>Copy text</CopyItem>
                    <MenuItem icon={ExternalLink} href={url}>
                        Open
                    </MenuItem>
                </Menu>
            </div>
        </section>
    );
}

export function OwnerItems({ snippet }: { snippet: SnippetResponse }) {
    const stranger = useStranger(snippet);
    const navigate = useNavigate();
    return stranger && <UserItems id={stranger} onAll={() => navigate(`/?${writeFilters({ ...NO_FILTERS, by: stranger })}`)} />;
}
