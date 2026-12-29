import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { answers } from "noiseless";
import { api, setDataPlaneUrl } from "./api";
import { AuthContext, type AuthState, type Session } from "./auth-context";
import { statusOf } from "./lib/errors";
import { beginAuthorizationFlow, completeAuthorizationFlow, selectBearerToken } from "./oidc";
import { clearToken, writeToken } from "./token";

const EMPTY_SESSION: Session = Object.freeze({ me: null, mode: null, oauthConfig: null });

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
        void Promise.all([
            api.authInfo(signal).catch(() => null),
            api.me(signal).catch((error: unknown) => (statusOf(error) === 401 ? null : undefined)),
        ]).then(([info, me]) => {
            if (signal.aborted) {
                return;
            }
            if (info) {
                setDataPlaneUrl(info.data_plane_url ?? null);
            }
            setSettled((prev) => ({
                epoch,
                session: {
                    me,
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
            writeToken(token);
            answers.forget();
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
            throw new Error("OAuth is not configured");
        }
        await beginAuthorizationFlow(oauthConfig);
    }, [mode, oauthConfig]);

    const completeOAuthLogin = useCallback(
        async (code: string, state: string) => {
            if (!oauthConfig) {
                throw new Error("OAuth is not configured");
            }
            const { tokens, place } = await completeAuthorizationFlow({
                code,
                state,
                config: oauthConfig,
            });
            await login(selectBearerToken(tokens));
            return place;
        },
        [login, oauthConfig],
    );

    const signOut = useCallback(() => {
        clearToken();
        answers.forget();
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
