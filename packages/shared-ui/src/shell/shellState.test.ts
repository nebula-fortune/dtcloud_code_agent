import { describe, expect, it } from "vitest";
import { shellReducer, type ShellState } from "./shellState";

type P = "explorer" | "search" | "git";
type B = "diff" | "review";
type M = "palette" | "shortcuts";
type S = ShellState<P, B, M>;

const base: S = { sidebarMode: "full", activePanel: "explorer", bottomTab: null, modal: null };

describe("shellReducer cycleSidebar", () => {
  it("cycles full → compact → hidden → full", () => {
    let s = base;
    s = shellReducer(s, { type: "cycleSidebar" });
    expect(s.sidebarMode).toBe("compact");
    s = shellReducer(s, { type: "cycleSidebar" });
    expect(s.sidebarMode).toBe("hidden");
    s = shellReducer(s, { type: "cycleSidebar" });
    expect(s.sidebarMode).toBe("full");
  });

  it("keeps panel/bottomTab/modal untouched", () => {
    const s: S = { ...base, bottomTab: "diff", modal: "palette" };
    const next = shellReducer(s, { type: "cycleSidebar" });
    expect(next.activePanel).toBe("explorer");
    expect(next.bottomTab).toBe("diff");
    expect(next.modal).toBe("palette");
  });
});

describe("shellReducer collapseSidebar", () => {
  it("collapses full → compact", () => {
    expect(shellReducer(base, { type: "collapseSidebar" }).sidebarMode).toBe("compact");
  });

  it("is a no-op (same reference) for compact and hidden", () => {
    const compact: S = { ...base, sidebarMode: "compact" };
    const hidden: S = { ...base, sidebarMode: "hidden" };
    expect(shellReducer(compact, { type: "collapseSidebar" })).toBe(compact);
    expect(shellReducer(hidden, { type: "collapseSidebar" })).toBe(hidden);
  });
});

describe("shellReducer selectPanel", () => {
  it("collapses to compact when already full on the same panel", () => {
    const next = shellReducer(base, { type: "selectPanel", panel: "explorer" });
    expect(next).toMatchObject({ sidebarMode: "compact", activePanel: "explorer" });
  });

  it("switches panel and forces full when on a different panel", () => {
    const next = shellReducer(base, { type: "selectPanel", panel: "git" });
    expect(next).toMatchObject({ sidebarMode: "full", activePanel: "git" });
  });

  it("opens the same panel to full when currently compact/hidden", () => {
    const compact: S = { ...base, sidebarMode: "compact" };
    const next = shellReducer(compact, { type: "selectPanel", panel: "explorer" });
    expect(next).toMatchObject({ sidebarMode: "full", activePanel: "explorer" });
  });
});

describe("shellReducer openPanel", () => {
  it("always switches panel and forces full, even on the same panel", () => {
    const next = shellReducer(base, { type: "openPanel", panel: "explorer" });
    expect(next).toMatchObject({ sidebarMode: "full", activePanel: "explorer" });
    const hidden: S = { ...base, sidebarMode: "hidden" };
    expect(shellReducer(hidden, { type: "openPanel", panel: "git" })).toMatchObject({
      sidebarMode: "full",
      activePanel: "git",
    });
  });
});

describe("shellReducer setSidebarMode", () => {
  it("sets the mode and is a no-op when unchanged", () => {
    expect(shellReducer(base, { type: "setSidebarMode", mode: "hidden" }).sidebarMode).toBe(
      "hidden",
    );
    expect(shellReducer(base, { type: "setSidebarMode", mode: "full" })).toBe(base);
  });
});

describe("shellReducer bottom tabs", () => {
  it("toggleBottomTab closes the same tab and switches to a different one", () => {
    const opened = shellReducer(base, { type: "toggleBottomTab", tab: "diff" });
    expect(opened.bottomTab).toBe("diff");
    const closed = shellReducer(opened, { type: "toggleBottomTab", tab: "diff" });
    expect(closed.bottomTab).toBeNull();
    const switched = shellReducer(opened, { type: "toggleBottomTab", tab: "review" });
    expect(switched.bottomTab).toBe("review");
  });

  it("openBottomTab opens; closeBottom clears", () => {
    const opened = shellReducer(base, { type: "openBottomTab", tab: "review" });
    expect(opened.bottomTab).toBe("review");
    expect(shellReducer(opened, { type: "openBottomTab", tab: "review" })).toBe(opened);
    expect(shellReducer(opened, { type: "closeBottom" }).bottomTab).toBeNull();
    expect(shellReducer(base, { type: "closeBottom" })).toBe(base);
  });
});

describe("shellReducer modal", () => {
  it("openModal sets; closeModal clears and is a no-op when already null", () => {
    const opened = shellReducer(base, { type: "openModal", modal: "palette" });
    expect(opened.modal).toBe("palette");
    expect(shellReducer(opened, { type: "closeModal" }).modal).toBeNull();
    expect(shellReducer(base, { type: "closeModal" })).toBe(base);
  });
});

describe("shellReducer escape priority", () => {
  it("closes an open modal first without touching the sidebar", () => {
    const s: S = { ...base, modal: "shortcuts" };
    const next = shellReducer(s, { type: "escape" });
    expect(next.modal).toBeNull();
    expect(next.sidebarMode).toBe("full");
  });

  it("collapses full → compact when no modal is open", () => {
    const next = shellReducer(base, { type: "escape" });
    expect(next).toMatchObject({ sidebarMode: "compact", modal: null });
  });

  it("is a no-op (same reference) when no modal and sidebar not full", () => {
    const compact: S = { ...base, sidebarMode: "compact" };
    const hidden: S = { ...base, sidebarMode: "hidden" };
    expect(shellReducer(compact, { type: "escape" })).toBe(compact);
    expect(shellReducer(hidden, { type: "escape" })).toBe(hidden);
  });
});
