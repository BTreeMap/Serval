// Read at every request: other tab may have signed out, or in as someone else.
const TOKEN_KEY = "serval.token";

/** `null`: signed out, no error. */
export const readToken = (): string | null => localStorage.getItem(TOKEN_KEY);

export const writeToken = (token: string): void => localStorage.setItem(TOKEN_KEY, token);

export const clearToken = (): void => localStorage.removeItem(TOKEN_KEY);
