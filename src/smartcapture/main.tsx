import React from "react";
import ReactDOM from "react-dom/client";
import { listen } from "@tauri-apps/api/event";
import { applyTheme, getStoredTheme, syncThemeFromSettings } from "@/lib/utils/theme";
import type { Theme } from "@/bindings";
import "@/i18n";
import SmartCapture from "./SmartCapture";
import "./SmartCapture.css";

applyTheme(getStoredTheme());
syncThemeFromSettings();
void listen<Theme>("theme-changed", (event) => applyTheme(event.payload));

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode><SmartCapture /></React.StrictMode>,
);
