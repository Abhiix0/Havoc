import { createRoot } from "react-dom/client";
import { isTauri } from "@tauri-apps/api/core";
import { BrowserPreview } from "./Ghost";
import { App } from "./App";
import "./styles.css";

const root = document.getElementById("root");
if (!root) throw new Error("Missing application root");

createRoot(root).render(isTauri() ? <App /> : <BrowserPreview />);
