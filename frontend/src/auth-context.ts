import { createContext, useContext } from "react";
import type { AuthMode, Me, OAuthFrontendConfig } from "./api";

/** One value: apart, screen could see new user with old mode. */
export interface Session {
    readonly me: Me | null;
    readonly mode: AuthMode | null;
    readonly oauthConfig: OAuthFrontendConfig | null;
}

export interface AuthState extends Session {
    /** Derived from probe, never stored. */
    readonly loading: boolean;
    readonly startOAuthLogin: () => Promise<void>;
    readonly completeOAuthLogin: (code: string, state: string) => Promise<void>;
    readonly signOut: () => void;
}

export const AuthContext = createContext<AuthState | null>(null);

/** Owner, unless it is user. */
export function useStranger({ owner_id: owner }: { owner_id: string | null }): string | undefined {
    const { me } = useAuth();
    return owner && owner !== me?.user_id ? owner : undefined;
}

export function useAuth(): AuthState {
    const ctx = useContext(AuthContext);
    if (!ctx) {
        throw new Error("useAuth must be used within an AuthProvider");
    }
    return ctx;
}
