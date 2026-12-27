import { FitAddon } from "@xterm/addon-fit";
import { Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { useEffect, useLayoutEffect, useRef } from "react";

import { runResize, runWrite } from "../lib/api";
import type { PtyDataEvent, PtyExitEvent } from "../lib/types";

interface RunTerminalProps {
  runId: string | null;
  running: boolean;
  visible: boolean;
  theme: string;
}

function decodeBase64(value: string): Uint8Array {
  const binary = atob(value);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) {
    bytes[i] = binary.charCodeAt(i);
  }
  return bytes;
}

const DARK_THEME = {
  background: "#1e1e1e",
  foreground: "#d4d4d4",
  cursor: "#d4d4d4",
  selectionBackground: "#264f78",
  black: "#000000",
  red: "#cd3131",
  green: "#0dbc79",
  yellow: "#e5e510",
  blue: "#2472c8",
  magenta: "#bc3fbc",
  cyan: "#11a8cd",
  white: "#e5e5e5",
  brightBlack: "#666666",
  brightRed: "#f14c4c",
  brightGreen: "#23d18b",
  brightYellow: "#f5f543",
  brightBlue: "#3b8eea",
  brightMagenta: "#d670d6",
  brightCyan: "#29b8db",
  brightWhite: "#e5e5e5",
};

const LIGHT_THEME = {
  ...DARK_THEME,
  background: "#ffffff",
  foreground: "#1f1f1f",
  cursor: "#1f1f1f",
  selectionBackground: "#add6ff",
  black: "#000000",
  white: "#555555",
  brightWhite: "#333333",
};

export function RunTerminal({ runId, running, visible, theme }: RunTerminalProps) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const terminalRef = useRef<Terminal | null>(null);
  const fitRef = useRef<FitAddon | null>(null);
  const runIdRef = useRef(runId);
  const runningRef = useRef(running);

  useLayoutEffect(() => {
    runIdRef.current = runId;
    runningRef.current = running;
  }, [runId, running]);

  useEffect(() => {
    const container = containerRef.current;
    if (!container) return;
    const terminal = new Terminal({
      cursorBlink: true,
      fontFamily: "'Maple Mono', 'JetBrains Mono', 'Fira Code', 'Cascadia Code', Consolas, monospace",
      fontSize: 13,
      lineHeight: 1.25,
      scrollback: 8000,
      theme: theme === "light" ? LIGHT_THEME : DARK_THEME,
      convertEol: false,
    });
    const fit = new FitAddon();
    terminal.loadAddon(fit);
    terminal.open(container);
    terminalRef.current = terminal;
    fitRef.current = fit;
    terminal.write("\x1b[2m点击“编译并运行”后，程序会在伪终端中启动；这里可以直接输入 cin 数据。\x1b[0m\r\n");

    const inputDisposable = terminal.onData((data) => {
      const currentRun = runIdRef.current;
      if (currentRun && runningRef.current) {
        void runWrite(currentRun, data).catch(() => undefined);
      }
    });
    const resizeDisposable = terminal.onResize(({ rows, cols }) => {
      const currentRun = runIdRef.current;
      if (currentRun && runningRef.current) {
        void runResize(currentRun, rows, cols).catch(() => undefined);
      }
    });

    let unlistenData: UnlistenFn | undefined;
    let unlistenExit: UnlistenFn | undefined;
    let disposed = false;
    void (async () => {
      const a = await listen<PtyDataEvent>("pty-data", (event) => {
        if (!disposed && event.payload.runId === runIdRef.current) {
          terminal.write(decodeBase64(event.payload.data));
        }
      });
      const b = await listen<PtyExitEvent>("pty-exit", (event) => {
        if (!disposed && event.payload.runId === runIdRef.current) {
          const code = event.payload.exitCode;
          terminal.write(`\r\n\x1b[36m[程序已退出${code == null ? "" : `，退出码 ${code}`}]\x1b[0m\r\n`);
          runningRef.current = false;
        }
      });
      if (disposed) {
        a();
        b();
      } else {
        unlistenData = a;
        unlistenExit = b;
      }
    })();

    const observer = new ResizeObserver(() => {
      if (container.clientWidth > 0 && container.clientHeight > 0) {
        try {
          fit.fit();
        } catch {
          // xterm can throw while being laid out; the next resize will retry.
        }
      }
    });
    observer.observe(container);
    try {
      fit.fit();
    } catch {
      // ignore initial fit failure
    }

    return () => {
      disposed = true;
      observer.disconnect();
      inputDisposable.dispose();
      resizeDisposable.dispose();
      unlistenData?.();
      unlistenExit?.();
      terminal.dispose();
      terminalRef.current = null;
      fitRef.current = null;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    const terminal = terminalRef.current;
    if (!terminal) return;
    terminal.options.theme = theme === "light" ? LIGHT_THEME : DARK_THEME;
  }, [theme]);

  useLayoutEffect(() => {
    const terminal = terminalRef.current;
    if (!terminal) return;
    terminal.reset();
    terminal.clear();
    terminal.write(
      runId
        ? "\x1b[2m── 新的运行会话 ──\x1b[0m\r\n"
        : "\x1b[2m点击“编译并运行”后，程序会在伪终端中启动；这里可以直接输入 cin 数据。\x1b[0m\r\n",
    );
    if (visible && fitRef.current) {
      try {
        fitRef.current.fit();
      } catch {
        // ignore
      }
      if (runId) terminal.focus();
    }
  }, [runId]);

  useEffect(() => {
    if (visible && fitRef.current) {
      try {
        fitRef.current.fit();
      } catch {
        // ignore
      }
    }
  }, [visible]);

  return <div ref={containerRef} className="terminal-container" style={{ display: visible ? "block" : "none" }} />;
}
