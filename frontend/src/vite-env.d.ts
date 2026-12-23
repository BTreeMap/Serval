/// <reference types="vite/client" />

interface ImportMetaEnv {
    /** Used when server names no address. */
    readonly VITE_DATA_PLANE_URL?: string;
}

interface ImportMeta {
    readonly env: ImportMetaEnv;
}
