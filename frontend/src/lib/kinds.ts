// What a snippet holds, read from its content type. A snippet stored as plain text, or as a type not listed
// here, is judged by the extension in its title, such as "deploy.sh".

export type Kind = "text" | "shell" | "code" | "json" | "config" | "markup" | "style" | "table" | "prose" | "image" | "feed";

// The types offered by name. Any other type can be typed in.
export const CONTENT_TYPES: readonly { type: string; name: string; kind: Kind }[] = [
    { type: "text/plain; charset=utf-8", name: "Plain text", kind: "text" },
    { type: "text/markdown; charset=utf-8", name: "Markdown", kind: "prose" },
    { type: "application/json", name: "JSON", kind: "json" },
    { type: "application/yaml", name: "YAML", kind: "config" },
    { type: "application/toml", name: "TOML", kind: "config" },
    { type: "text/x-shellscript; charset=utf-8", name: "Shell script", kind: "shell" },
    { type: "text/html; charset=utf-8", name: "HTML", kind: "markup" },
    { type: "text/css; charset=utf-8", name: "CSS", kind: "style" },
    { type: "text/javascript; charset=utf-8", name: "JavaScript", kind: "code" },
    { type: "application/xml", name: "XML", kind: "markup" },
    { type: "text/csv; charset=utf-8", name: "CSV", kind: "table" },
    { type: "text/tab-separated-values; charset=utf-8", name: "TSV", kind: "table" },
    { type: "image/svg+xml", name: "SVG", kind: "image" },
    { type: "application/rss+xml", name: "RSS", kind: "feed" },
    { type: "application/atom+xml", name: "Atom", kind: "feed" },
];

export const PLAIN_TEXT = CONTENT_TYPES[0].type;

const essence = (type: string) => type.split(";")[0].trim().toLowerCase();

const BY_TYPE = new Map<string, Kind>([
    ...CONTENT_TYPES.map(({ type, kind }) => [essence(type), kind] as const),
    ["application/x-sh", "shell"],
    ["application/javascript", "code"],
    ["application/x-yaml", "config"],
    ["text/yaml", "config"],
    ["text/xml", "markup"],
]);

const BY_EXTENSION = new Map<string, Kind>(
    (
        [
            ["shell", "sh bash zsh fish ps1"],
            ["code", "js mjs ts tsx jsx py rs go c h cpp java kt rb php lua sql"],
            ["json", "json jsonl jsonc"],
            ["config", "yaml yml toml ini conf cfg env service"],
            ["markup", "html htm xml"],
            ["style", "css scss"],
            ["table", "csv tsv"],
            ["prose", "md markdown"],
            ["image", "svg"],
        ] as const
    ).flatMap(([kind, extensions]) => extensions.split(" ").map((e) => [e, kind] as const)),
);

export function kindOf(contentType: string, title: string | null | undefined): Kind {
    const type = essence(contentType);
    const known = BY_TYPE.get(type) ?? (type.endsWith("+json") ? "json" : type.endsWith("+xml") ? "markup" : undefined);
    if (known && known !== "text") return known;
    const extension = /\.([a-z\d]+)$/i.exec(title?.trim() ?? "")?.[1].toLowerCase();
    return (extension && BY_EXTENSION.get(extension)) || "text";
}

export const nameOf = (contentType: string) => CONTENT_TYPES.find(({ type }) => type === contentType)?.name ?? contentType;
