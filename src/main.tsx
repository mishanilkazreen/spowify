import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import "./styles/base.css";
import "./styles/shell.css";
import "./styles/content.css";

async function start() {
  if (import.meta.env.DEV && new URLSearchParams(location.search).has("mock")) {
    const { installMock } = await import("./dev/mock");
    installMock();
  }
  createRoot(document.getElementById("root")!).render(
    <StrictMode>
      <App />
    </StrictMode>,
  );
}

start();
