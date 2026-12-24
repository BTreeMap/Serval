import type { ReactNode } from "react";
import { Link } from "react-router-dom";
import { ChevronLeft, Copy, LogOut } from "lucide-react";
import { CopyItem } from "#kit/Copy.tsx";
import { Menu, MenuItem } from "#kit/Menu.tsx";
import { Avatar } from "#kit/Tile.tsx";
import { readAhead } from "#kit/useAnswer.ts";
import { shortId } from "#kit/words.ts";
import { useAuth } from "./auth-context";
import { sourcesOf } from "./sources";

const read = (to: string) => readAhead(() => sourcesOf(new URL(to, window.location.origin)));

// `state`: router state for page that Back leads to.
export function Page({ back, state, children }: { back?: string; state?: unknown; children: ReactNode }) {
    return (
        <div className="page">
            <header>
                {back && (
                    <Link {...read(back)} to={back} state={state} className="button icon back" title="Back" aria-label="Back">
                        <ChevronLeft size={24} aria-hidden />
                    </Link>
                )}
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
            <CopyItem text={me.user_id} icon={Copy}>
                Copy user ID
            </CopyItem>
            {mode === "oauth" && (
                <MenuItem icon={LogOut} onSelect={signOut}>
                    Sign out
                </MenuItem>
            )}
        </Menu>
    );
}
