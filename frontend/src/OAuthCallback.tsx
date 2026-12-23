import { useEffect, useState } from "react";
import { Navigate, useNavigate, useSearchParams } from "react-router-dom";
import { Button } from "#kit/Button.tsx";
import { Gate } from "#kit/Gate.tsx";
import { Note } from "#kit/Note.tsx";
import { useAuth } from "./auth-context";
import { serval } from "./face";

// Where the identity provider sends the user back: trades the code for a token, then opens the dashboard.
// It waits for the first probe, which fetches the OAuth settings that the trade needs.
export function OAuthCallback() {
    const [params] = useSearchParams();
    const navigate = useNavigate();
    const { mode, loading, completeOAuthLogin } = useAuth();
    const [failed, setFailed] = useState<string | null>(null);

    const code = params.get("code");
    const state = params.get("state");
    const refused = params.get("error")
        ? (params.get("error_description") ?? params.get("error"))
        : !code || !state
          ? "The identity provider sent back an incomplete answer. Sign in again."
          : null;

    useEffect(() => {
        if (loading || mode !== "oauth" || refused || !code || !state) return;
        let left = false;
        completeOAuthLogin(code, state).then(
            () => left || navigate("/", { replace: true }),
            (cause: unknown) => left || setFailed(cause instanceof Error ? cause.message : "The sign-in did not finish. Try again."),
        );
        return () => {
            left = true;
        };
    }, [loading, mode, refused, code, state, completeOAuthLogin, navigate]);

    if (!loading && mode !== "oauth") return <Navigate to="/" replace />;

    const error = refused ?? failed;
    return (
        <Gate face={serval}>
            <Button kind="main" busy={!error} onClick={() => navigate("/", { replace: true })}>
                {error ? "Try again" : "Signing in"}
            </Button>
            {error && <Note>{error}</Note>}
        </Gate>
    );
}
