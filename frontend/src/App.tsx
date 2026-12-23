import { Navigate, Route, Routes } from "react-router-dom";
import { AuthProvider } from "./AuthProvider";
import { useAuth } from "./auth-context";
import { Home } from "./Home";
import { OAuthCallback } from "./OAuthCallback";
import { SignIn } from "./SignIn";
import { Snippet } from "./Snippet";

export function App() {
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
