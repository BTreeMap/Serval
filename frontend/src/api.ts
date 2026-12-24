// Only place that calls `fetch`.

import { ApiError } from "./lib/api-error";
import { normalizeNewlines, type UpdateRequest } from "./lib/draft";

export interface SnippetResponse {
    id: string;
    content_type: string;
    title?: string | null;
    description?: string | null;
    owner_id: string | null;
}

/** Same as `MAX_PAGE_LIMIT` of server. */
export const MAX_PAGE_LIMIT = 50;

/** `version_number` comes from server, never from position in loaded list. */
export interface HistoryItem {
    target_hash: string;
    editor_id: string;
    changed_at: string;
    version_number: number;
}

export interface VersionContent {
    target_hash: string;
    content: string;
}

/** `history_count` = whole ledger, `history` = newest page. */
export interface SnippetDetail {
    id: string;
    content_type: string;
    title?: string | null;
    description?: string | null;
    owner_id: string | null;
    history_count: number;
    history: HistoryItem[];
    history_next_cursor: string | null;
    history_limit: number;
}

export interface SnippetListResponse {
    snippets: SnippetSummary[];
    next_cursor: string | null;
    limit: number;
}

export interface HistoryPageResponse {
    history: HistoryItem[];
    next_cursor: string | null;
    limit: number;
}

export interface PageParams {
    limit?: number;
    cursor?: string | null;
}

export interface ListParams extends PageParams {
    q?: string;
    owner_id?: string;
}

export interface SnippetSummary {
    id: string;
    content_type: string;
    title?: string | null;
    description?: string | null;
    owner_id: string | null;
    updated_at: string;
}

export interface Me {
    user_id: string;
    /** For display only. */
    email?: string;
    is_admin: boolean;
}

export type AuthMode = "none" | "oauth" | "cloudflare";

export interface AuthInfo {
    mode: AuthMode;
    data_plane_url?: string | null;
    oauth?: OAuthFrontendConfig | null;
}

export interface OAuthFrontendConfig {
    issuer_url: string;
    client_id: string;
    scopes: string;
    redirect_uri: string;
}

export interface OidcDiscoveryResponse {
    authorization_endpoint: string;
    token_endpoint: string;
}

export interface OidcTokenResponse {
    access_token: string;
    token_type: string;
    expires_in?: number;
    id_token?: string;
    scope?: string;
    refresh_token?: string;
}

export interface CreateRequest {
    content: string;
    content_type?: string;
    title?: string;
    description?: string;
}

export { ApiError };

let authToken: string | null = null;

export function setAuthToken(token: string | null): void {
    authToken = token;
}

let dataPlaneBaseUrl: string | null = null;

export function setDataPlaneUrl(url: string | null): void {
    const trimmed = url?.trim().replace(/\/+$/, "");
    dataPlaneBaseUrl = trimmed ? trimmed : null;
}

async function request<T>(
    path: string,
    init: RequestInit & { json?: unknown } = {},
): Promise<T> {
    const { json, headers, ...rest } = init;
    const finalHeaders = new Headers(headers);

    if (json !== undefined) {
        finalHeaders.set("Content-Type", "application/json");
    }
    if (authToken) {
        finalHeaders.set("Authorization", `Bearer ${authToken}`);
    }

    const response = await fetch(path, {
        ...rest,
        headers: finalHeaders,
        body: json !== undefined ? JSON.stringify(json) : rest.body,
    });

    if (!response.ok) {
        throw new ApiError(response.status, await extractError(response));
    }

    if (response.status === 204) {
        return undefined as T;
    }
    return (await response.json()) as T;
}

async function extractError(response: Response): Promise<string> {
    try {
        const body = (await response.json()) as { error?: string };
        if (body.error) {
            return body.error;
        }
    } catch {
        // Not JSON: proxy answered, not Serval.
    }
    return `Serval answered with an error (HTTP ${response.status}). Try again.`;
}

function queryOf(params: ListParams): string {
    const search = new URLSearchParams();
    for (const [name, value] of Object.entries(params)) {
        if (value) {
            search.set(name, String(value));
        }
    }
    const query = search.toString();
    return query ? `?${query}` : "";
}

export const api = {
    authInfo(signal?: AbortSignal): Promise<AuthInfo> {
        return request<AuthInfo>("/api/auth-info", { signal });
    },

    async getOidcDiscovery(issuerUrl: string): Promise<OidcDiscoveryResponse> {
        const discoveryUrl = `${issuerUrl.replace(/\/$/, "")}/.well-known/openid-configuration`;
        const response = await fetch(discoveryUrl);
        if (!response.ok) {
            throw new ApiError(response.status, await extractError(response));
        }
        return (await response.json()) as OidcDiscoveryResponse;
    },

    async exchangeOidcCode(params: {
        tokenEndpoint: string;
        code: string;
        clientId: string;
        redirectUri: string;
        codeVerifier: string;
    }): Promise<OidcTokenResponse> {
        const body = new URLSearchParams({
            grant_type: "authorization_code",
            code: params.code,
            client_id: params.clientId,
            redirect_uri: params.redirectUri,
            code_verifier: params.codeVerifier,
        });

        const response = await fetch(params.tokenEndpoint, {
            method: "POST",
            headers: { "Content-Type": "application/x-www-form-urlencoded" },
            body,
        });
        if (!response.ok) {
            throw new ApiError(response.status, await extractError(response));
        }
        return (await response.json()) as OidcTokenResponse;
    },

    me(signal?: AbortSignal): Promise<Me> {
        return request<Me>("/api/me", { signal });
    },

    listSnippets(params: ListParams = {}, signal?: AbortSignal): Promise<SnippetListResponse> {
        return request<SnippetListResponse>(`/api/snippets${queryOf(params)}`, { signal });
    },

    createSnippet(payload: CreateRequest): Promise<SnippetResponse> {
        const normalizedPayload = {
            ...payload,
            content: normalizeNewlines(payload.content),
        };
        return request<SnippetResponse>("/api/snippets", {
            method: "POST",
            json: normalizedPayload,
        });
    },

    getSnippet(
        id: string,
        params: PageParams = {},
        signal?: AbortSignal,
    ): Promise<SnippetDetail> {
        return request<SnippetDetail>(
            `/api/snippets/${encodeURIComponent(id)}${queryOf(params)}`,
            { signal },
        );
    },

    listSnippetHistory(
        id: string,
        params: PageParams = {},
        signal?: AbortSignal,
    ): Promise<HistoryPageResponse> {
        return request<HistoryPageResponse>(
            `/api/snippets/${encodeURIComponent(id)}/history${queryOf(params)}`,
            { signal },
        );
    },

    updateSnippet(id: string, update: UpdateRequest): Promise<SnippetResponse> {
        const normalizedUpdate = { ...update };
        if (normalizedUpdate.content !== undefined) {
            normalizedUpdate.content = normalizeNewlines(normalizedUpdate.content);
        }
        return request<SnippetResponse>(`/api/snippets/${encodeURIComponent(id)}`, {
            method: "PATCH",
            json: normalizedUpdate,
        });
    },

    getVersion(id: string, hash: string, signal?: AbortSignal): Promise<VersionContent> {
        return request<VersionContent>(
            `/api/snippets/${encodeURIComponent(id)}/versions/${encodeURIComponent(hash)}`,
            { signal },
        );
    },

    restoreVersion(id: string, hash: string): Promise<SnippetResponse> {
        return request<SnippetResponse>(
            `/api/snippets/${encodeURIComponent(id)}/restore`,
            {
                method: "POST",
                json: { target_hash: hash },
            },
        );
    },
};

const BUILD_TIME_DATA_PLANE_URL: string | null =
    import.meta.env.VITE_DATA_PLANE_URL?.trim().replace(/\/+$/, "") || null;

/** Server's address first, then address given at build, then port 3000 of this host. */
export function deliveryUrl(id: string): string {
    const base =
        dataPlaneBaseUrl ??
        BUILD_TIME_DATA_PLANE_URL ??
        `${window.location.protocol}//${window.location.hostname}:3000`;
    return new URL(encodeURIComponent(id), `${base}/`).toString();
}
