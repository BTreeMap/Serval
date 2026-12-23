// Imports inside `lib/` carry the `.ts` extension so this core runs unbundled
// under `node --test`. Nothing here may import from outside `lib/`.
import { ApiError } from "./api-error.ts";

/** The user-facing message for an unknown thrown value.
 *
 *  Only an `ApiError` carries a message the Control Plane intended a human to
 *  read; anything else (a `TypeError` from a dropped connection, a parse
 *  failure) means that no usable answer came. */
export function messageOf(err: unknown): string {
    return err instanceof ApiError ? err.message : "Serval did not answer. Try again.";
}
