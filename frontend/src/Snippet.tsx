import { useMemo } from "react";
import { useLocation, useMatch, useNavigate, useParams } from "react-router-dom";
import { ExternalLink, Link as LinkIcon, Pencil } from "lucide-react";
import { Button, CopyButton, CopyMenuItem, Empty, InPlace, Menu, MenuItem, Unroll, useAnswer, UserMenuItems, useStart } from "noiseless";
import { api, deliveryUrl, type SnippetResponse, type SnippetSummary } from "./api";
import { useStranger } from "./auth-context";
import { Composer } from "./Composer";
import { serval } from "./emblem";
import { changesFrom, type Draft } from "./lib/draft";
import { NO_FILTERS, writeFilters } from "./lib/filters";
import { Page } from "./Page";
import { changing, MISSING, reread, snippet, textOf } from "./sources";
import { SnippetTile } from "./SnippetTile";
import { titleOf } from "./title";
import { Unread } from "./Unread";
import { Versions } from "./Versions";

// Router state: list that was before, and pressed row.
export interface SnippetState {
    readonly list?: string;
    readonly snippet?: SnippetSummary;
    /** Edit was pressed on snippet's own page: browser's Back leads there. */
    readonly isStep?: boolean;
}

interface Opened {
    readonly id: string;
    readonly from: SnippetState | null;
}

// Each asks for itself: form must not start from what page has shown for an hour.
export function Snippet() {
    const { id = "" } = useParams<{ id: string }>();
    const editing = useMatch("/s/:id/edit") !== null;
    const from = useLocation().state as SnippetState | null;
    return editing ? <Editing key={id} id={id} from={from} /> : <Reading key={id} id={id} from={from} />;
}

function Missing({ from }: { from: SnippetState | null }) {
    return (
        <Page back={`/${from?.list ?? ""}`} isStep={from?.list !== undefined}>
            <Empty emblem={serval}>{MISSING}</Empty>
        </Page>
    );
}

function Reading({ id, from }: Opened) {
    const answer = useAnswer(snippet(id));
    const { value: open } = answer;
    if (open === null) return <Missing from={from} />;
    // Pressed row is enough for head, before first answer.
    const known = open?.detail ?? from?.snippet;
    return (
        <Page back={`/${from?.list ?? ""}`} isStep={from?.list !== undefined}>
            {known && <Head snippet={known} from={from} text={open?.text} error={open && answer.error} />}
            {answer.tag === "failed" ? (
                <Unread answer={answer} />
            ) : (
                <Unroll ready={open !== undefined} paper={known !== undefined}>
                    <pre className="paper mono">{open?.text}</pre>
                </Unroll>
            )}
            {open && <Versions open={open} />}
        </Page>
    );
}

// Fresh answer only: saving over old text could undo someone's work.
function Editing({ id, from }: Opened) {
    const answer = useAnswer(snippet(id));
    const open = useStart(answer);
    const navigate = useNavigate();
    const start = useMemo<Draft | undefined>(
        () => (open ? { title: open.detail.title ?? "", description: open.detail.description ?? "", content: open.text, contentType: open.detail.content_type } : undefined),
        [open],
    );
    const show = () => void (from?.isStep ? navigate(-1) : navigate(`/s/${id}`, { replace: true, state: from }));
    const save = async (draft: Draft, isHere: () => boolean) => {
        const change = start && changesFrom(start, draft);
        if (change) {
            await changing(api.updateSnippet(id, change));
            await reread(id);
        }
        if (isHere()) show();
    };
    if (answer.value === null) return <Missing from={from} />;
    return (
        <Page back={`/s/${id}`} state={from} isStep={from?.isStep}>
            {!start && answer.tag === "failed" ? (
                <Unread answer={answer} />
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
                <Button icon={Pencil} onClick={() => navigate(`/s/${id}/edit`, { state: { ...from, isStep: true } satisfies SnippetState })}>
                    Edit
                </Button>
                <Menu ring>
                    <OwnerItems snippet={known} />
                    <CopyMenuItem text={text ?? (() => textOf(id))}>Copy text</CopyMenuItem>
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
    return stranger && <UserMenuItems id={stranger} onAll={() => navigate(`/?${writeFilters({ ...NO_FILTERS, by: stranger })}`)} />;
}
