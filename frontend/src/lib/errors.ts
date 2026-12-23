// `.ts` in imports: `lib/` runs unbundled under `node --test`, imports nothing outside itself.
import { ApiError } from "./api-error.ts";

/** Only `ApiError` has words meant for user. */
export function messageOf(err: unknown): string {
    return err instanceof ApiError ? err.message : "Serval did not answer. Try again.";
}
