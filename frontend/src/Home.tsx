import { useMemo, useState } from "react";
import { Link, useNavigate } from "react-router-dom";
import { ExternalLink, Link as LinkIcon, Pencil } from "lucide-react";
import { Empty } from "#kit/Animal.tsx";
import { Button } from "#kit/Button.tsx";
import { CopyButton, CopyIcon, CopyItem } from "#kit/Copy.tsx";
import { Made } from "#kit/Made.tsx";
import { Menu, MenuItem } from "#kit/Menu.tsx";
import { Note } from "#kit/Note.tsx";
import { day } from "#kit/words.ts";
import { api, deliveryUrl, type SnippetListResponse, type SnippetResponse, type SnippetSummary } from "./api";
import { Composer } from "./Composer";
import { serval } from "./face";
import { EMPTY } from "./lib/draft";
import type { Page as ListPage } from "./lib/pagination";
import { messageOfRemote, valueOf } from "./lib/remote-data";
import { useCursorPager } from "./lib/useCursorPager";
import { useRemoteQuery } from "./lib/useRemoteQuery";
import { Page } from "./Page";
import { loadPrefetched, prefetchKey, useHoverPrefetch } from "./prefetch";
import { SnippetTile } from "./SnippetTile";
import { titleOf } from "./title";

const toPage = (response: SnippetListResponse): ListPage<SnippetSummary> => ({ items: response.snippets, nextCursor: response.next_cursor });
const nextPage = (cursor: string, signal: AbortSignal) => api.listSnippets({ cursor }, signal).then(toPage);

export function Home() {
    const [made, setMade] = useState<SnippetResponse | null>(null);
    const key = prefetchKey.snippetsList();
    // A first read may use what a hover fetched. The read after a create must not: it could predate the snippet.
    const list = useRemoteQuery(key, (signal, isRevalidation) =>
        isRevalidation ? api.listSnippets({}, signal) : loadPrefetched(key, () => api.listSnippets({}, signal)),
    );
    // Keyed on the response, which a failed refresh keeps: the pages already loaded stay.
    const response = valueOf(list.state);
    const pager = useCursorPager(useMemo(() => response && toPage(response), [response]), nextPage);
    const error = messageOfRemote(list.state) ?? (pager.more.tag === "failed" ? pager.more.message : null);

    return (
        <Page>
            {made ? (
                <Made tile={<SnippetTile snippet={made} large />} name={titleOf(made)} sub={deliveryUrl(made.id)} again="New snippet" onAgain={() => setMade(null)}>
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
                        void list.refresh();
                    }}
                />
            )}
            <section className="group">
                <h2>Snippets</h2>
                {error && <Note>{error}</Note>}
                {response && pager.items.length === 0 && <Empty face={serval}>No snippets yet</Empty>}
                <ul className="list">
                    {pager.items.map((s) => (
                        <Row key={s.id} snippet={s} />
                    ))}
                </ul>
                {pager.nextCursor && (
                    <div className="line center">
                        <Button busy={pager.more.tag === "loading"} onClick={pager.loadMore}>
                            Show more
                        </Button>
                    </div>
                )}
            </section>
        </Page>
    );
}

function Row({ snippet }: { snippet: SnippetSummary }) {
    const { id } = snippet;
    const navigate = useNavigate();
    const warm = useHoverPrefetch(prefetchKey.snippetDetail(id), () => api.getSnippet(id));
    const url = deliveryUrl(id);
    return (
        <li className="row">
            <SnippetTile snippet={snippet} />
            <Link {...warm} to={`/s/${id}`} className="what">
                <span className="cut">{titleOf(snippet)}</span>
                <span className="soft small cut">{day(Date.parse(snippet.updated_at))}</span>
            </Link>
            <span className="ends">
                <CopyIcon text={url} label="Copy link" />
                <Menu>
                    <CopyItem text={() => api.getSnippet(id).then((s) => api.getVersion(id, s.history[0].target_hash)).then((v) => v.content)}>Copy text</CopyItem>
                    <MenuItem icon={ExternalLink} href={url}>
                        Open
                    </MenuItem>
                    <MenuItem icon={Pencil} onSelect={() => navigate(`/s/${id}/edit`)}>
                        Edit
                    </MenuItem>
                </Menu>
            </span>
        </li>
    );
}
