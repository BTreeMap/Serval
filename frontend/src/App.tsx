import { useLayoutEffect } from "react";
import { Navigate, Route, Routes, useLocation, useNavigationType } from "react-router-dom";
import { AuthProvider } from "./AuthProvider";
import { useAuth } from "./auth-context";
import { Home } from "./Home";
import { OAuthCallback } from "./OAuthCallback";
import { SignIn } from "./SignIn";
import { Snippet } from "./Snippet";

export function App() {
    // A new page starts at its top. The browser keeps the place of one that Back or Forward returns to.
    const { key } = useLocation();
    const returning = useNavigationType() === "POP";
    useLayoutEffect(() => {
        if (!returning) window.scrollTo(0, 0);
    }, [key, returning]);

    return (
        <AuthProvider>
            <Routes>
                <Route path="/auth/callback" element={<OAuthCallback />} />
                <Route path="*" element={<SignedIn />} />
            </Routes>
        </AuthProvider>
    );
}

// With AUTH_MODE=none, and behind Cloudflare Access, the first probe already finds a user.
function SignedIn() {
    const { me, loading } = useAuth();
    if (loading) return null;
    if (!me) return <SignIn />;
    return (
        <Routes>
            <Route path="/" element={<Home />} />
            <Route path="/s/:id/edit?" element={<Snippet />} />
            <Route path="*" element={<Navigate to="/" replace />} />
        </Routes>
    );
}
