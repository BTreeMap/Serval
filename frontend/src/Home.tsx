import { useMemo, useState } from "react";
import { Link, useLocation, useNavigate } from "react-router-dom";
import { ExternalLink, Link as LinkIcon, Pencil, Search } from "lucide-react";
import {
    answers,
    CopyButton,
    CopyIconButton,
    CopyMenuItem,
    day,
    Empty,
    IconButton,
    InPlace,
    Made,
    Menu,
    MenuItem,
    More,
    SearchField,
    speculate,
    Unread,
    Unroll,
    useAnswer,
    useKept,
    Whose,
} from "noiseless";
import { api, deliveryUrl, type SnippetResponse, type SnippetSummary } from "./api";
import { useAuth } from "./auth-context";
import { Composer } from "./Composer";
import { serval } from "./emblem";
import { EMPTY } from "./lib/draft";
import { isFiltered, readFilters, writeFilters, type Filters } from "./lib/filters";
import { Page } from "./Page";
import { OwnerItems, type SnippetState } from "./Snippet";
import { SnippetTile } from "./SnippetTile";
import { moreSnippets, snippet as source, snippets, textOf } from "./sources";
import { titleOf } from "./title";

export function Home() {
    const [made, setMade] = useState<SnippetResponse | null>(null);

    return (
        <Page>
            {made ? (
                <Made mark={<SnippetTile snippet={made} large />} name={titleOf(made)} sub={deliveryUrl(made.id)} again="New snippet" onAgain={() => setMade(null)}>
                    <CopyButton text={deliveryUrl(made.id)} icon={LinkIcon} autoFocus>
                        Copy link
                    </CopyButton>
                </Made>
            ) : (
                <Composer
                    start={EMPTY}
                    action="Create"
                    onSave={async ({ title, description, content, contentType }) => {
                        setMade(await api.createSnippet({ content, content_type: contentType, title, description }));
                        answers.changed("snippets");
                    }}
                />
            )}
            <Snippets />
        </Page>
    );
}

function Snippets() {
    const { search: address } = useLocation();
    const navigate = useNavigate();
    const { me, mode } = useAuth();
    const filters = useMemo(() => readFilters(address), [address]);
    const filter = (next: Filters) => navigate(`/?${writeFilters(next)}`, { replace: true });
    // Rows stay while next answer is on its way: typing never blinks.
    const [answer, isAsking] = useKept(useAnswer(snippets(filters)));
    const { value: list, error } = answer;
    const [searching, setSearching] = useState(false);

    // Address holds search. Closing clears it.
    const searchOpen = searching || filters.q !== "";
    const toggleSearch = () => {
        setSearching(!searchOpen);
        if (filters.q) filter({ ...filters, q: "" });
    };

    return (
        <section className="group">
            <div className="line">
                <h2>
                    <InPlace error={list && error}>
                        <span>Snippets</span>
                    </InPlace>
                </h2>
                {me && <Whose me={me.user_id} everyone={me.is_admin && mode !== "none"} by={filters.by} onChange={(by) => filter({ ...filters, by })} />}
                <span className="grow" />
                <span className="ends">
                    <IconButton label="Search" icon={Search} aria-pressed={searchOpen} onClick={toggleSearch} />
                </span>
            </div>
            {searchOpen && <SearchField q={filters.q} onSearch={(q) => filter({ ...filters, q })} onClose={toggleSearch} />}
            {answer.tag === "failed" ? (
                <Unread emblem={serval} busy={answer.busy}>
                    {answer.error}
                </Unread>
            ) : (
                <Unroll ready={list !== undefined}>
                    {list?.items.length === 0 && <Empty emblem={serval}>{isFiltered(filters) ? "Nothing found" : "No snippets yet"}</Empty>}
                    <ul className="list" aria-busy={isAsking}>
                        {list?.items.map((s) => (
                            <Row key={s.id} snippet={s} list={address} />
                        ))}
                    </ul>
                </Unroll>
            )}
            <More next={list?.next ?? null} read={(next) => moreSnippets(filters, next)} />
        </section>
    );
}

function Row({ snippet, list }: { snippet: SnippetSummary; list: string }) {
    const { id } = snippet;
    const navigate = useNavigate();
    const url = deliveryUrl(id);
    const state: SnippetState = { list, snippet };
    return (
        <li className="row">
            <SnippetTile snippet={snippet} />
            <Link {...speculate(() => [source(id)])} to={`/s/${id}`} state={state} className="what">
                <span className="cut">{titleOf(snippet)}</span>
                <span className="soft small cut">{day(Date.parse(snippet.updated_at))}</span>
            </Link>
            <span className="ends">
                <CopyIconButton text={url} label="Copy link" />
                <Menu onOpen={() => answers.ahead(source(id))}>
                    <OwnerItems snippet={snippet} />
                    <CopyMenuItem text={() => textOf(id)}>Copy text</CopyMenuItem>
                    <MenuItem icon={ExternalLink} href={url}>
                        Open
                    </MenuItem>
                    <MenuItem icon={Pencil} onSelect={() => navigate(`/s/${id}/edit`, { state })}>
                        Edit
                    </MenuItem>
                </Menu>
            </span>
        </li>
    );
}
