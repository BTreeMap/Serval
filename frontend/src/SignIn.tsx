import { useState } from "react";
import { Button } from "#kit/Button.tsx";
import { Gate } from "#kit/Gate.tsx";
import { Note } from "#kit/Note.tsx";
import { useAuth } from "./auth-context";
import { serval } from "./face";

export function SignIn() {
    const { mode, startOAuthLogin } = useAuth();
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState<string | null>(null);

    const start = async () => {
        // Cloudflare Access signs the user in on its own page, which a reload brings up.
        if (mode !== "oauth") return window.location.reload();
        setBusy(true);
        setError(null);
        try {
            await startOAuthLogin();
        } catch (cause) {
            setBusy(false);
            setError(cause instanceof Error ? cause.message : "The sign-in did not start. Try again.");
        }
    };

    return (
        <Gate face={serval}>
            <Button kind="main" busy={busy} onClick={start}>
                {mode === null ? "Try again" : "Sign in"}
            </Button>
            {mode === null && <Note>Serval did not answer.</Note>}
            {error && <Note>{error}</Note>}
        </Gate>
    );
}
