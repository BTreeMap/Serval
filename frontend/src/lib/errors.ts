// `lib/` runs unbundled under `node --test`, so this imports nothing.

/** Answer that is no success, or none at all. */
export class ApiError extends Error {
    /** `undefined`: nobody answered. */
    readonly status: number | undefined;

    constructor(status?: number, reason = "No response") {
        super(reason);
        this.name = "ApiError";
        this.status = status;
    }
}

export const statusOf = (error: unknown): number | undefined => (error instanceof ApiError ? error.status : undefined);

/** Here or at proxy. Page comes back with sign-in, and until then nothing typed is lost. */
export const SIGNED_OUT = "Reload to sign in";

/** Nobody said whether it was done. */
export const isUnsure = (error: unknown): boolean => (statusOf(error) ?? 500) >= 500;

/** Only `ApiError` has words meant for user. */
export const messageOf = (error: unknown): string => {
    if (statusOf(error) === 401) return SIGNED_OUT;
    return error instanceof ApiError ? error.message : "No response";
};
