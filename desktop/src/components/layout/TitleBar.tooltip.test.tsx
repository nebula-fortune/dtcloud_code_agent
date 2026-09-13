import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { TitleBar } from "./TitleBar";
import { onModelChanged, tauriGetModelConfig, tauriGetProjectPath } from "../../lib/tauri";

vi.mock("../../lib/tauri", () => ({
  windowMinimize: vi.fn(),
  windowToggleMaximize: vi.fn(),
  windowClose: vi.fn(),
  tauriGetProjectPath: vi.fn(),
  tauriGetModelConfig: vi.fn(),
  onModelChanged: vi.fn(),
}));

vi.mock("@dtcloud/shared-ui/hooks/useTheme", () => ({
  useTheme: () => ({ resolvedTheme: "dark", toggleTheme: vi.fn() }),
}));

describe("TitleBar icon tooltips", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(tauriGetProjectPath).mockResolvedValue("/home/user/project");
    vi.mocked(tauriGetModelConfig).mockReturnValue(new Promise(() => {}));
    vi.mocked(onModelChanged).mockResolvedValue(vi.fn());
  });

  it("shows a shared Tooltip on focus and hides it on blur", async () => {
    render(<TitleBar mode="build" onModeChange={() => {}} />);
    const themeButton = screen.getByRole("button", { name: "titleBar.toggleTheme" });

    fireEvent.focus(themeButton);
    const tooltip = await screen.findByRole("tooltip", {}, { timeout: 1000 });
    expect(tooltip).toHaveTextContent("titleBar.toggleTheme");

    fireEvent.blur(themeButton);
    await waitFor(() => expect(screen.queryByRole("tooltip")).not.toBeInTheDocument());
  });

  it("keeps tooltips off the native title attribute", () => {
    render(<TitleBar mode="build" onModeChange={() => {}} />);
    for (const name of ["titleBar.toggleTheme", "titleBar.minimize", "titleBar.maximize", "titleBar.close"]) {
      expect(screen.getByRole("button", { name })).not.toHaveAttribute("title");
    }
  });
});
