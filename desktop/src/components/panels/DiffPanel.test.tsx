import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { tauriGitDiff, tauriGitDiscard, tauriGitStage, tauriGitStatus } from "../../lib/tauri";
import { DiffPanel } from "./DiffPanel";

vi.mock("../../lib/tauri", () => ({
  tauriGitStatus: vi.fn(),
  tauriGitDiff: vi.fn(),
  tauriGitStage: vi.fn(),
  tauriGitDiscard: vi.fn(),
}));

describe("DiffPanel", () => {
  beforeEach(() => {
    vi.mocked(tauriGitStatus).mockReset();
    vi.mocked(tauriGitDiff).mockReset();
    vi.mocked(tauriGitStage).mockReset();
    vi.mocked(tauriGitDiscard).mockReset();
    vi.mocked(tauriGitStage).mockResolvedValue(undefined);
    vi.mocked(tauriGitDiscard).mockResolvedValue({ restored: [], deleted_untracked: [] });
  });

  it("renders files from the git status response contract", async () => {
    vi.mocked(tauriGitStatus).mockResolvedValue({
      files: [
        {
          path: "src/main.rs",
          status: "M",
          additions: 2,
          deletions: 1,
          staged: false,
          has_unstaged: true,
          untracked: false,
        },
      ],
      current_diff: "",
    });
    vi.mocked(tauriGitDiff).mockResolvedValue("+changed");

    render(<DiffPanel />);

    expect(await screen.findByText("src/main.rs")).toBeInTheDocument();
    await waitFor(() => expect(tauriGitDiff).toHaveBeenCalledWith("src/main.rs"));
    expect(await screen.findByText("+changed")).toBeInTheDocument();
  });

  it("prioritizes a file from the completed turn", async () => {
    vi.mocked(tauriGitStatus).mockResolvedValue({
      files: [
        { path: "unrelated.ts", status: "M", additions: 0, deletions: 0, staged: false, has_unstaged: true, untracked: false },
        { path: "src/agent.rs", status: "M", additions: 0, deletions: 0, staged: false, has_unstaged: true, untracked: false },
      ],
      current_diff: "",
    });
    vi.mocked(tauriGitDiff).mockResolvedValue("+turn change");

    render(<DiffPanel preferredPaths={["src/agent.rs"]} />);

    await waitFor(() => expect(tauriGitDiff).toHaveBeenCalledWith("src/agent.rs"));
  });

  it("accepts a file and confirms destructive discard", async () => {
    vi.mocked(tauriGitStatus).mockResolvedValue({
      files: [{
        path: "src/agent.rs",
        status: "?",
        additions: 0,
        deletions: 0,
        staged: false,
        has_unstaged: false,
        untracked: true,
      }],
      current_diff: "",
    });
    vi.mocked(tauriGitDiff).mockResolvedValue("+new file");
    vi.mocked(tauriGitDiscard).mockResolvedValue({
      restored: [],
      deleted_untracked: ["src/agent.rs"],
    });
    render(<DiffPanel preferredPaths={["src/agent.rs"]} />);

    fireEvent.click(await screen.findByRole("button", { name: "diff.acceptFile" }));
    await waitFor(() => expect(tauriGitStage).toHaveBeenCalledWith(["src/agent.rs"]));

    fireEvent.click(screen.getByRole("button", { name: "diff.discardFile" }));
    expect(screen.getByRole("alertdialog")).toHaveTextContent("src/agent.rs");
    fireEvent.click(screen.getByRole("button", { name: "diff.confirmDiscard" }));
    await waitFor(() => expect(tauriGitDiscard).toHaveBeenCalledWith(["src/agent.rs"]));
  });
});
