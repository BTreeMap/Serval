import { useState } from "react";
import { Link, useNavigate } from "react-router-dom";
import { ExternalLink, Link as LinkIcon, Pencil } from "lucide-react";
import { Empty } from "#kit/Animal.tsx";
import { ahead, changed, get } from "#kit/answers.ts";
import { CopyButton, CopyIcon, CopyItem } from "#kit/Copy.tsx";
import { Made } from "#kit/Made.tsx";
import { Menu, MenuItem } from "#kit/Menu.tsx";
import { More } from "#kit/More.tsx";
import { Note } from "#kit/Note.tsx";
import { Unroll } from "#kit/Unroll.tsx";
import { readAhead, useAnswer } from "#kit/useAnswer.ts";
import { day } from "#kit/words.ts";
import { api, deliveryUrl, type SnippetResponse, type SnippetSummary } from "./api";
import { Composer } from "./Composer";
import { serval } from "./face";
import { EMPTY } from "./lib/draft";
import { Page } from "./Page";
import { SnippetTile } from "./SnippetTile";
import { moreSnippets, snippet as source, snippets } from "./sources";
import { titleOf } from "./title";

export function Home() {
    const [made, setMade] = useState<SnippetResponse | null>(null);
    const { value: list, error } = useAnswer(snippets);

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
                        changed(snippets.key);
                    }}
                />
            )}
            <section className="group">
                <h2>Snippets</h2>
                {error && <Note>{error}</Note>}
                {(list || !error) && (
                    <Unroll ready={list !== undefined}>
                        {list?.items.length === 0 && <Empty face={serval}>No snippets yet</Empty>}
                        <ul className="list">
                            {list?.items.map((s) => (
                                <Row key={s.id} snippet={s} />
                            ))}
                        </ul>
                    </Unroll>
                )}
                <More next={list?.next ?? null} read={moreSnippets} />
            </section>
        </Page>
    );
}

function Row({ snippet }: { snippet: SnippetSummary }) {
    const { id } = snippet;
    const navigate = useNavigate();
    const url = deliveryUrl(id);
    return (
        <li className="row">
            <SnippetTile snippet={snippet} />
            <Link {...readAhead(() => [source(id)])} to={`/s/${id}`} state={snippet} className="what">
                <span className="cut">{titleOf(snippet)}</span>
                <span className="soft small cut">{day(Date.parse(snippet.updated_at))}</span>
            </Link>
            <span className="ends">
                <CopyIcon text={url} label="Copy link" />
                <Menu onOpen={() => ahead(source(id))}>
                    <CopyItem text={() => get(source(id)).then((open) => open.text)}>Copy text</CopyItem>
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
