import { Braces, CodeXml, FileText, Hash, Image, Palette, Rss, Settings2, SquareCode, Table2, Terminal, type LucideIcon } from "lucide-react";
import { Tile } from "#kit/Tile.tsx";
import { kindOf, type Kind } from "./lib/kinds";

const ICON: Record<Kind, LucideIcon> = {
    text: FileText,
    shell: Terminal,
    code: SquareCode,
    json: Braces,
    config: Settings2,
    markup: CodeXml,
    style: Palette,
    table: Table2,
    prose: Hash,
    image: Image,
    feed: Rss,
};

// The icon says what a snippet holds, the tone which snippet it is.
export function SnippetTile({ snippet: s, large, by }: { snippet: { id: string; content_type: string; title?: string | null }; large?: boolean; by?: string }) {
    return <Tile id={s.id} icon={ICON[kindOf(s.content_type, s.title)]} large={large} by={by} />;
}
