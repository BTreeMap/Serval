import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { BrowserRouter } from "react-router-dom";
import "noiseless/kit.css";
import "./index.css";
import { answers } from "noiseless";
import { App } from "./App.tsx";
import { sourcesOf } from "./sources.ts";

// Together with sign-in check, not after it.
answers.ahead(...sourcesOf(window.location));

createRoot(document.getElementById("root")!).render(
    <StrictMode>
        <BrowserRouter>
            <App />
        </BrowserRouter>
    </StrictMode>,
);
