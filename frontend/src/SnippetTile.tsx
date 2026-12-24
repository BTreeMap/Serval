import { Braces, CodeXml, FileText, Hash, Image, Palette, Rss, Settings2, SquareCode, Table2, Terminal, type LucideIcon } from "lucide-react";
import { Tile } from "#kit/Tile.tsx";
import type { SnippetResponse } from "./api";
import { useStranger } from "./auth-context";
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

// Icon = what it holds, tone = which one.
export function SnippetTile({ snippet: s, large }: { snippet: SnippetResponse; large?: boolean }) {
    return <Tile id={s.id} icon={ICON[kindOf(s.content_type, s.title)]} large={large} by={useStranger(s)} />;
}
