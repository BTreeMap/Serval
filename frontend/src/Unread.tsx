import { Unread as Unreadable, type Answer } from "noiseless";
import { serval } from "./emblem";
import { SIGNED_OUT } from "./lib/errors";

/** Why there is nothing here. Its button asks again, or brings back the sign-in. */
export const Unread = ({ answer }: { answer: Answer<unknown> & { readonly error?: string } }) => (
    <Unreadable
        emblem={serval}
        busy={answer.tag === "failed" && answer.busy}
        onRetry={answer.error === SIGNED_OUT ? () => window.location.reload() : undefined}
    >
        {answer.error ?? ""}
    </Unreadable>
);
