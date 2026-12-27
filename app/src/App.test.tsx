import { describe, it, expect, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import { formatTimeMs, defaultJobOptions } from "./types";
import App from "./App";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn().mockRejectedValue(new Error("mocked")),
  convertFileSrc: (p: string) => p,
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn().mockResolvedValue(() => {}),
}));

vi.mock("@tauri-apps/plugin-dialog", () => ({
  open: vi.fn(),
  save: vi.fn(),
}));

vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({
    onDragDropEvent: vi.fn().mockResolvedValue(() => {}),
  }),
}));

vi.mock("@tauri-apps/plugin-opener", () => ({
  openUrl: vi.fn().mockResolvedValue(undefined),
}));

describe("Atiratolo UI helpers & App render", () => {
  it("formats timestamps accurately", () => {
    expect(formatTimeMs(0)).toBe("00:00");
    expect(formatTimeMs(65_000)).toBe("01:05");
    expect(formatTimeMs(3_661_000)).toBe("01:01:01");
  });

  it("provides Hungarian-first defaults with 5-minute chunks and cost cap", () => {
    const opts = defaultJobOptions();
    expect(opts.lang_hint).toBe("hu");
    expect(opts.target_chunk_secs).toBe(300);
    expect(opts.max_chunk_secs).toBe(480);
    expect(opts.job_cost_cap_usd).toBe(5.0);
  });

  it("renders main workspace shell", () => {
    render(<App />);
    expect(screen.getByText("Átiratoló")).toBeTruthy();
    expect(screen.getByText(/Helyi hang- vagy videófájl kiválasztása/i)).toBeTruthy();
  });
});
