// The SDK's stylesheets in the order it gives (theme, shell, desk pieces), then the app's.
import "@oxy-hq/sdk/theme.css";
import "@oxy-hq/sdk/shell.css";
import "@oxy-hq/sdk/ui.css";
import "./index.css";

import { OxyAppProvider } from "@oxy-hq/sdk";
import { OxyShell } from "@oxy-hq/sdk/shell";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";

// Production injects the base path; `pnpm dev` serves the manifest under Vite's base.
const manifestOptions = import.meta.env.DEV
  ? { manifestUrl: `${import.meta.env.BASE_URL}oxy-app.json` }
  : undefined;

const rootEl = document.getElementById("root");
if (!rootEl) throw new Error("missing #root");

// <OxyShell> is Oxygen's rail and top bar, so People sits among the org's other apps.
createRoot(rootEl).render(
  <StrictMode>
    <OxyAppProvider manifestOptions={manifestOptions}>
      <OxyShell>
        <App />
      </OxyShell>
    </OxyAppProvider>
  </StrictMode>
);
