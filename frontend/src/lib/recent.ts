// What this tab read lately, by key. A screen seen before is there at once while it is read again.
// It is bounded, never written to disk, and signing out empties it.
const KEPT = 100;
const values = new Map<string, unknown>();

export function remember<T>(key: string, value: T): T {
    values.delete(key);
    values.set(key, value);
    if (values.size > KEPT) forget(values.keys().next().value!);
    return value;
}

export const recall = <T>(key: string) => values.get(key) as T | undefined;

export function forget(key: string): void {
    values.delete(key);
}

export function forgetAll(): void {
    values.clear();
}
