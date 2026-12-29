// Only place that calls `fetch`.

import type { UpdateRequest } from "./lib/draft";
import { ApiError } from "./lib/errors";
import { readToken } from "./token";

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

let dataPlaneBaseUrl: string | null = null;

export function setDataPlaneUrl(url: string | null): void {
    dataPlaneBaseUrl = url;
}

async function jsonOf<T>(url: string, init: RequestInit): Promise<T> {
    // Offline, blocked, gone: browsers word it differently.
    const response = await fetch(url, init).catch((): never => {
        throw new ApiError();
    });
    // Not JSON: something in between answered.
    const body = (await response.json().catch(() => undefined)) as unknown;
    if (response.ok && body !== undefined) return body as T;
    // Broke off on its way.
    if (response.ok) throw new ApiError();
    const { error } = (body ?? {}) as { error?: string };
    throw new ApiError(response.status, error ?? (response.status < 500 ? "Request failed" : undefined));
}

function request<T>(path: string, { json, ...rest }: RequestInit & { json?: unknown } = {}): Promise<T> {
    // Cloudflare Access then says 401 when its session is over. Without this it sends to its own page, which `fetch` cannot follow.
    const headers = new Headers({ "X-Requested-With": "XMLHttpRequest" });
    const token = readToken();
    if (token) headers.set("Authorization", `Bearer ${token}`);
    if (json !== undefined) headers.set("Content-Type", "application/json");
    return jsonOf<T>(path, { ...rest, headers, body: json === undefined ? undefined : JSON.stringify(json) });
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

    /** Identity provider must not get our token. */
    getOidcDiscovery(issuerUrl: string): Promise<OidcDiscoveryResponse> {
        return jsonOf(`${issuerUrl.replace(/\/$/, "")}/.well-known/openid-configuration`, {});
    },

    exchangeOidcCode(params: {
        tokenEndpoint: string;
        code: string;
        clientId: string;
        redirectUri: string;
        codeVerifier: string;
    }): Promise<OidcTokenResponse> {
        // Form, as its content type says by itself.
        const body = new URLSearchParams({
            grant_type: "authorization_code",
            code: params.code,
            client_id: params.clientId,
            redirect_uri: params.redirectUri,
            code_verifier: params.codeVerifier,
        });
        return jsonOf(params.tokenEndpoint, { method: "POST", body });
    },

    me(signal?: AbortSignal): Promise<Me> {
        return request<Me>("/api/me", { signal });
    },

    listSnippets(params: ListParams = {}, signal?: AbortSignal): Promise<SnippetListResponse> {
        return request<SnippetListResponse>(`/api/snippets${queryOf(params)}`, { signal });
    },

    createSnippet(snippet: CreateRequest): Promise<SnippetResponse> {
        return request<SnippetResponse>("/api/snippets", { method: "POST", json: snippet });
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

    updateSnippet(id: string, change: UpdateRequest): Promise<SnippetResponse> {
        return request<SnippetResponse>(`/api/snippets/${encodeURIComponent(id)}`, { method: "PATCH", json: change });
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
