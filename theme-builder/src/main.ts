import { isTauri } from "@tauri-apps/api/core";
import { startApp } from "./app";

if (!isTauri()) {
  document.body.textContent =
    "The Nova Boot Theme Builder only works in its own app window. Close this browser tab and start the app.";
} else {
  try {
    startApp();
  } catch (e) {
    document.body.textContent = `The Nova Boot Theme Builder failed to start: ${e instanceof Error ? e.message : e}`;
  }
}
