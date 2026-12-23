import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { forgetAll } from "#kit/answers.ts";
import { api, setAuthToken, setDataPlaneUrl } from "./api";
import { AuthContext, type AuthState, type Session } from "./auth-context";
import { beginAuthorizationFlow, completeAuthorizationFlow, selectBearerToken } from "./oidc";

const TOKEN_KEY = "serval.token";

const EMPTY_SESSION: Session = Object.freeze({ me: null, mode: null, oauthConfig: null });

// Token of last sign-in, on every request from start.
setAuthToken(localStorage.getItem(TOKEN_KEY));

/**
 * One probe answers all: with `AUTH_MODE=none` or behind Cloudflare Access it needs no token.
 * Its result is one value, so no screen sees half of it.
 */
export function AuthProvider({ children }: { children: React.ReactNode }) {
    const [epoch, setEpoch] = useState(0);
    const [settled, setSettled] = useState<{ epoch: number; session: Session } | null>(null);

    // Those who wait for probe that their own `login` started.
    const waiters = useRef<(() => void)[]>([]);

    useEffect(() => {
        const controller = new AbortController();
        const { signal } = controller;
        // Failing `/api/me` = signed out, no error.
        void Promise.all([
            api.authInfo(signal).catch(() => null),
            api.me(signal).catch(() => null),
        ]).then(([info, identity]) => {
            if (signal.aborted) {
                return;
            }
            if (info) {
                setDataPlaneUrl(info.data_plane_url ?? null);
            }
            setSettled((prev) => ({
                epoch,
                session: {
                    me: identity,
                    // Failed `authInfo` keeps what is known.
                    mode: info ? info.mode : (prev?.session.mode ?? null),
                    oauthConfig: info
                        ? (info.oauth ?? null)
                        : (prev?.session.oauthConfig ?? null),
                },
            }));
            const pending = waiters.current;
            waiters.current = [];
            for (const resolve of pending) {
                resolve();
            }
        });
        return () => controller.abort();
    }, [epoch]);

    /** Resolves once result is on screen. */
    const probe = useCallback(
        () =>
            new Promise<void>((resolve) => {
                waiters.current.push(resolve);
                setEpoch((previous) => previous + 1);
            }),
        [],
    );

    const login = useCallback(
        async (token: string) => {
            localStorage.setItem(TOKEN_KEY, token);
            setAuthToken(token);
            await probe();
        },
        [probe],
    );

    const session = settled?.session ?? EMPTY_SESSION;
    const loading = settled === null || settled.epoch !== epoch;
    const { me, mode, oauthConfig } = session;

    const startOAuthLogin = useCallback(async () => {
        if (mode !== "oauth") {
            return;
        }
        if (!oauthConfig) {
            throw new Error("This server has no OAuth settings. Ask the person who runs it to add them.");
        }
        await beginAuthorizationFlow(oauthConfig);
    }, [mode, oauthConfig]);

    const completeOAuthLogin = useCallback(
        async (code: string, state: string) => {
            if (!oauthConfig) {
                throw new Error("This server has no OAuth settings. Ask the person who runs it to add them.");
            }
            const tokenResponse = await completeAuthorizationFlow({
                code,
                state,
                config: oauthConfig,
            });
            await login(selectBearerToken(tokenResponse));
        },
        [login, oauthConfig],
    );

    const signOut = useCallback(() => {
        localStorage.removeItem(TOKEN_KEY);
        setAuthToken(null);
        forgetAll();
        setSettled((prev) =>
            prev === null ? prev : { ...prev, session: { ...prev.session, me: null } },
        );
    }, []);

    const value = useMemo<AuthState>(
        () => ({
            me,
            mode,
            oauthConfig,
            loading,
            startOAuthLogin,
            completeOAuthLogin,
            signOut,
        }),
        [me, mode, oauthConfig, loading, startOAuthLogin, completeOAuthLogin, signOut],
    );

    return <AuthContext value={value}>{children}</AuthContext>;
}
