import { render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { tauriGitDiff, tauriGitStatus } from "../../lib/tauri";
import { DiffPanel } from "./DiffPanel";

vi.mock("../../lib/tauri", () => ({
  tauriGitStatus: vi.fn(),
  tauriGitDiff: vi.fn(),
}));

describe("DiffPanel", () => {
  beforeEach(() => {
    vi.mocked(tauriGitStatus).mockReset();
    vi.mocked(tauriGitDiff).mockReset();
  });

  it("renders files from the git status response contract", async () => {
    vi.mocked(tauriGitStatus).mockResolvedValue({
      files: [
        {
          path: "src/main.rs",
          status: "M",
          additions: 2,
          deletions: 1,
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
        { path: "unrelated.ts", status: "M", additions: 0, deletions: 0 },
        { path: "src/agent.rs", status: "M", additions: 0, deletions: 0 },
      ],
      current_diff: "",
    });
    vi.mocked(tauriGitDiff).mockResolvedValue("+turn change");

    render(<DiffPanel preferredPaths={["src/agent.rs"]} />);

    await waitFor(() => expect(tauriGitDiff).toHaveBeenCalledWith("src/agent.rs"));
  });
});
