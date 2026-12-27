import ReactDOM from "react-dom/client";

import App from "./App";
import { initMonaco } from "./lib/monaco";
import "./styles.css";

initMonaco();

async function boot() {
  // Load the bundled editor font before Monaco creates its first model so text
  // metrics are stable from the very first frame. A failed font still renders
  // with the fallback stack.
  try {
    await Promise.all([
      document.fonts.load('400 16px "Maple Mono"'),
      document.fonts.load('700 16px "Maple Mono"'),
    ]);
  } catch {
    // fall through to the fallback fonts
  }
  ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(<App />);
}

void boot();
