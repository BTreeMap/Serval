/** How large a response a template allows.
 *
 *  Every query value shares one request head, so a response can grow past the
 *  template only through a key that is written many times. */

export interface Repeated {
    readonly key: string;
    readonly count: number;
}

export interface TemplateCost extends Repeated {
    /** About the most bytes one response can have. */
    readonly largestResponse: number;
}

/** Largest request head the server accepts: `MAX_HEAD` in `src/delivery/http.rs`. */
const REQUEST_HEAD = 16 * 1024;
/** Repeats of one key worth a notice: together they can add 1 MiB. */
const MANY = 64;

/** The cost of a template that repeats a key many times, else `null`. */
export function templateCost(text: string): TemplateCost | null {
    const repeated = mostRepeatedKey(text, MANY);
    return (
        repeated && {
            ...repeated,
            largestResponse: text.length + repeated.count * REQUEST_HEAD,
        }
    );
}

const OPEN = 0x7b;
const CLOSE = 0x7d;
const IS_KEY = new Uint8Array(128);
for (const char of "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_") {
    IS_KEY[char.charCodeAt(0)] = 1;
}

/** Keys per bucket. A bucket is 16 integers, one cache line: five of
 *  (hash, second hash, count), then how many placeholders found no room. */
const WAYS = 5;
let table = new Int32Array(0);

/** The most repeated key, or `null` if none occurs `limit` times.
 *
 *  The grammar is the server's (`src/renderer.rs`): `{{`, one or more of
 *  `[A-Za-z0-9_]`, `}}`. `placeholder-cases.json` holds both to it.
 *
 *  Runs on every edit. The browser's own search skips text between openers, and
 *  each character of a placeholder is read once: keys are counted by hash, with
 *  no string built per key. */
export function mostRepeatedKey(text: string, limit: number): Repeated | null {
    // Fewer openers than `limit`: no key can reach it.
    for (let seen = 0, at = 0; seen < limit; seen++, at += 2) {
        at = text.indexOf("{{", at);
        if (at < 0) return null;
    }

    // About one bucket for every 256 characters.
    const bits = Math.max(4, 32 - Math.clz32(text.length >>> 8));
    if (table.length < 16 << bits) table = new Int32Array(16 << bits);
    else table.fill(0, 0, 16 << bits);
    const t = table;

    let best = 0;
    let bestStart = 0;
    let bestEnd = 0;
    let crowded = 0;
    let i = text.indexOf("{{");
    while (i >= 0) {
        i += 2;
        let c = text.charCodeAt(i);
        // `{{{`: only the last two braces of a run can open.
        while (c === OPEN) c = text.charCodeAt(++i);
        const start = i;
        let h1 = 0;
        let h2 = 0;
        // Past the end `c` is NaN, which is not below 128.
        while (c < 128 && IS_KEY[c] === 1) {
            h1 = Math.imul(h1 ^ c, 0x01000193);
            h2 = Math.imul(h2 + c, 0x9e3779b1);
            c = text.charCodeAt(++i);
        }
        const end = i;
        if (c === CLOSE && end > start && text.charCodeAt(end + 1) === CLOSE) {
            // Zero marks a free way, so the first hash is never zero.
            h1 = Math.imul(h1 ^ (h1 >>> 15), 0x85ebca6b) | 1;
            let way = (h1 >>> (32 - bits)) << 4;
            const last = way + 3 * WAYS;
            while (way < last && t[way] !== 0 && (t[way] !== h1 || t[way + 1] !== h2)) way += 3;
            if (way < last) {
                t[way] = h1;
                t[way + 1] = h2;
                const count = ++t[way + 2];
                if (count > best) {
                    best = count;
                    bestStart = start;
                    bestEnd = end;
                }
            } else if (++t[last] > crowded) {
                crowded = t[last];
            }
            i = end + 2;
            c = text.charCodeAt(i);
        }
        // The next opener is often right here; otherwise search for it.
        if (c !== OPEN || text.charCodeAt(i + 1) !== OPEN) i = text.indexOf("{{", i);
    }

    // A repeated key may be among those that found no room.
    if (crowded >= limit && crowded > best) return countEveryKey(text, limit);
    return best < limit ? null : { key: text.slice(bestStart, bestEnd), count: best };
}

function countEveryKey(text: string, limit: number): Repeated | null {
    const counts = new Map<string, number>();
    let best: Repeated | null = null;
    for (const [, key] of text.matchAll(/\{\{([A-Za-z0-9_]+)\}\}/g)) {
        const count = (counts.get(key) ?? 0) + 1;
        counts.set(key, count);
        if (count >= limit && count > (best?.count ?? 0)) best = { key, count };
    }
    return best;
}
