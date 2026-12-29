import type { MouseEvent, ReactNode } from "react";
import { Link, useNavigate } from "react-router-dom";
import { ChevronLeft, Copy, LogOut } from "lucide-react";
import { Avatar, CopyMenuItem, Menu, MenuItem, shortId, speculate } from "noiseless";
import { useAuth } from "./auth-context";
import { sourcesOf } from "./sources";

const read = (to: string) => speculate(() => sourcesOf(new URL(to, window.location.origin)));

interface BackTo {
    readonly to: string;
    /** Router state for that page. */
    readonly state?: unknown;
    /** It was there just before: then arrow is browser's Back, which keeps place in list. */
    readonly isStep?: boolean;
}

export function Page({ back, state, isStep, children }: Omit<BackTo, "to"> & { back?: string; children: ReactNode }) {
    return (
        <div className="page">
            <header>
                {back && <Back to={back} state={state} isStep={isStep} />}
                <Link {...read("/")} to="/" className="app">
                    <img src="/favicon.svg" alt="" width={36} height={36} />
                    Serval
                </Link>
                <Account />
            </header>
            <main>{children}</main>
        </div>
    );
}

function Back({ to, state, isStep }: BackTo) {
    const navigate = useNavigate();
    const step = (event: MouseEvent) => {
        // Pressed with a key, it opens a tab.
        if (!isStep || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
        event.preventDefault();
        void navigate(-1);
    };
    return (
        <Link {...read(to)} to={to} state={state} replace={state !== undefined} onClick={step} className="button icon back" title="Back" aria-label="Back">
            <ChevronLeft size={24} aria-hidden />
        </Link>
    );
}

function Account() {
    const { me, mode, signOut } = useAuth();
    if (!me) return null;
    const name = me.email ?? shortId(me.user_id);
    return (
        <Menu
            label={name}
            trigger={<Avatar id={me.user_id} />}
            head={
                <div className="who">
                    <Avatar id={me.user_id} large />
                    <span className="cut">{name}</span>
                    {me.is_admin && <span className="soft small">Admin</span>}
                </div>
            }
        >
            <CopyMenuItem text={me.user_id} icon={Copy}>
                Copy user ID
            </CopyMenuItem>
            {mode === "oauth" && (
                <MenuItem icon={LogOut} onSelect={signOut}>
                    Sign out
                </MenuItem>
            )}
        </Menu>
    );
}
