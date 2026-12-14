import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import App from "./App";
import Flyout from "./glance/Flyout";
import Hud from "./glance/Hud";
import Widget from "./live/Widget";
import Overlay from "./live/Overlay";
import "./styles.css";
import { installDiagnostics } from "./diag";

try {
  installDiagnostics();
} catch {
  /* diagnostics are optional */
}

// One bundle, several windows: the Glance flyout (and pinned widget) and HUD windows load
// index.html#/flyout[?pinned=1] and index.html#/hud; AI builds add the live widget (#/widget) and the
// gaming overlay (#/overlay).
const route = window.location.hash;
const Root = route.startsWith("#/flyout")
  ? Flyout
  : route.startsWith("#/hud")
    ? Hud
    : route.startsWith("#/widget")
      ? Widget
      : route.startsWith("#/overlay")
        ? Overlay
        : App;

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <Root />
  </StrictMode>,
);
