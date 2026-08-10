import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { GitPanel } from "./GitPanel";
import { tauriGitCommit, tauriGitInfo } from "../../lib/tauri";
import type { GitInfo } from "../../types";

vi.mock("../../lib/tauri", () => ({
  tauriGitInfo: vi.fn(),
  tauriGitCommit: vi.fn(),
}));

describe("GitPanel loading state", () => {
  it("does not show an empty history while Git information is loading", async () => {
    let resolveInfo: ((info: GitInfo) => void) | undefined;
    vi.mocked(tauriGitInfo).mockReturnValue(new Promise((resolve) => { resolveInfo = resolve; }));

    render(<GitPanel />);

    expect(screen.getByRole("status")).toHaveTextContent("git.loading");
    expect(screen.queryByText("git.noCommits")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "git.refresh" })).toBeDisabled();

    await act(async () => {
      resolveInfo?.({ branch: "master", commits: [] });
    });

    await waitFor(() => expect(screen.getByText("master")).toBeInTheDocument());
    expect(screen.queryByRole("status")).not.toBeInTheDocument();
    expect(screen.getByText("git.noCommits")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "git.refresh" })).toBeEnabled();
  });

  it("shows a load error instead of an empty history", async () => {
    vi.mocked(tauriGitInfo).mockRejectedValue(new Error("repository unavailable"));

    render(<GitPanel />);

    await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent("repository unavailable"));
    expect(screen.queryByText("git.noCommits")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "git.retry" })).toBeInTheDocument();
  });

  it("commits with the macOS keyboard shortcut", async () => {
    vi.mocked(tauriGitInfo).mockResolvedValue({ branch: "master", commits: [] });
    vi.mocked(tauriGitCommit).mockResolvedValue(undefined);
    render(<GitPanel />);
    const input = screen.getByPlaceholderText("git.commitPlaceholder");

    fireEvent.change(input, { target: { value: "feat: improve shortcuts" } });
    fireEvent.keyDown(input, { key: "Enter", metaKey: true });

    await waitFor(() => {
      expect(tauriGitCommit).toHaveBeenCalledWith("feat: improve shortcuts");
      expect(input).toHaveValue("");
    });
    expect(input).toHaveAttribute("aria-keyshortcuts", "Control+Enter Meta+Enter");
  });
});
