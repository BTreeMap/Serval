import { useEffect, useEffectEvent, useState } from "react";
import { Navigate, useNavigate, useSearchParams } from "react-router-dom";
import { Button, Gate, Note } from "noiseless";
import { useAuth } from "./auth-context";
import { serval } from "./emblem";

// Waits for first probe: trade needs OAuth settings it fetches.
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
          ? "Incomplete answer from the identity provider"
          : null;

    // Code works once. Trade ends with another probe: its `loading` and new settings must not start trade again.
    const trade = useEffectEvent(completeOAuthLogin);
    useEffect(() => {
        if (mode !== "oauth" || refused || !code || !state) return;
        let left = false;
        trade(code, state).then(
            (place) => left || navigate(place, { replace: true }),
            (cause: unknown) => left || setFailed(cause instanceof Error ? cause.message : "Sign-in failed"),
        );
        return () => {
            left = true;
        };
    }, [mode, refused, code, state, navigate]);

    if (!loading && mode !== "oauth") return <Navigate to="/" replace />;

    const error = refused ?? failed;
    return (
        <Gate emblem={serval}>
            <Button kind="main" busy={!error} onClick={() => navigate("/", { replace: true })}>
                {error ? "Try again" : "Signing in"}
            </Button>
            {error && <Note>{error}</Note>}
        </Gate>
    );
}
