import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { BrowserRouter } from "react-router-dom";
import "#kit/kit.css";
import "./index.css";
import { ahead } from "#kit/answers.ts";
import { App } from "./App.tsx";
import { sourcesOf } from "./sources.ts";

// Ask for page's contents together with who is here, not after.
ahead(...sourcesOf(window.location.pathname));

createRoot(document.getElementById("root")!).render(
    <StrictMode>
        <BrowserRouter>
            <App />
        </BrowserRouter>
    </StrictMode>,
);
