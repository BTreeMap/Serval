import { useEffectEvent, useLayoutEffect, useRef } from "react";
import { Navigate, Route, Routes, useLocation, useNavigationType } from "react-router-dom";
import { AuthProvider } from "./AuthProvider";
import { useAuth } from "./auth-context";
import { Home } from "./Home";
import { OAuthCallback } from "./OAuthCallback";
import { SignIn } from "./SignIn";
import { Snippet } from "./Snippet";

// New page starts at top. Same page with other filters keeps place, and browser does for Back and Forward.
function usePlace() {
    const { key, pathname } = useLocation();
    const how = useNavigationType();
    const shown = useRef(pathname);
    const arrive = useEffectEvent(() => {
        const stays = how === "POP" || (how === "REPLACE" && pathname === shown.current);
        shown.current = pathname;
        if (!stays) window.scrollTo(0, 0);
    });
    useLayoutEffect(() => arrive(), [key]);
}

export function App() {
    usePlace();
    return (
        <AuthProvider>
            <Routes>
                <Route path="/auth/callback" element={<OAuthCallback />} />
                <Route path="*" element={<SignedIn />} />
            </Routes>
        </AuthProvider>
    );
}

// `AUTH_MODE=none`, Cloudflare Access: first probe finds user already. Without a mode page does not know where links lead.
function SignedIn() {
    const { me, mode, loading } = useAuth();
    if (loading) return null;
    if (me === null || mode === null) return <SignIn />;
    return (
        <Routes>
            <Route path="/" element={<Home />} />
            <Route path="/s/:id/edit?" element={<Snippet />} />
            <Route path="*" element={<Navigate to="/" replace />} />
        </Routes>
    );
}
