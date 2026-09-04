import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { GitPanel } from "./GitPanel";
import {
  tauriGitCommit, tauriGitInfo, tauriGitStatus, tauriGitStage,
  tauriGitPush, tauriGitPull, tauriGitUnstage, tauriGitDiff,
} from "../../lib/tauri";
import type { GitInfo, GitStatus } from "../../types";

vi.mock("../../lib/tauri", () => ({
  tauriGitInfo: vi.fn(),
  tauriGitCommit: vi.fn(),
  tauriGitStatus: vi.fn(),
  tauriGitStage: vi.fn(),
  tauriGitUnstage: vi.fn(),
  tauriGitDiff: vi.fn(),
  tauriGitDiscard: vi.fn(),
  tauriGitPush: vi.fn(),
  tauriGitPull: vi.fn(),
}));

const emptyStatus: GitStatus = { files: [], current_diff: "" };

describe("GitPanel loading state", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(tauriGitStatus).mockResolvedValue(emptyStatus);
    vi.mocked(tauriGitCommit).mockResolvedValue(undefined);
  });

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
    // 空提交历史（空仓库）显示 noCommits 而不是工作区的 noChanges
    expect(screen.getByText("git.noCommits")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "git.refresh" })).toBeEnabled();
  });

  it("shows a load error instead of an empty history", async () => {
    vi.mocked(tauriGitInfo).mockRejectedValue(new Error("repository unavailable"));

    render(<GitPanel />);

    await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent("repository unavailable"));
    expect(screen.queryByText("git.noCommits")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "common.retry" })).toBeInTheDocument();
  });

  it("commits with the macOS keyboard shortcut", async () => {
    vi.mocked(tauriGitInfo).mockResolvedValue({ branch: "master", commits: [] });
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

  it("preserves a new draft typed while a commit is pending", async () => {
    let resolveCommit: (() => void) | undefined;
    vi.mocked(tauriGitInfo).mockResolvedValue({ branch: "master", commits: [] });
    vi.mocked(tauriGitCommit).mockReturnValue(new Promise((resolve) => { resolveCommit = resolve; }));
    render(<GitPanel />);
    const input = screen.getByPlaceholderText("git.commitPlaceholder");

    fireEvent.change(input, { target: { value: "  first commit  " } });
    fireEvent.click(screen.getByRole("button", { name: "git.commit" }));
    expect(tauriGitCommit).toHaveBeenCalledWith("first commit");

    fireEvent.change(input, { target: { value: "next commit" } });
    await act(async () => { resolveCommit?.(); });

    expect(input).toHaveValue("next commit");
  });
});

describe("GitPanel working copy changes", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(tauriGitCommit).mockResolvedValue(undefined);
    vi.mocked(tauriGitStage).mockResolvedValue(undefined);
    vi.mocked(tauriGitUnstage).mockResolvedValue(undefined);
    vi.mocked(tauriGitDiff).mockResolvedValue("diff --git a/src/main.rs b/src/main.rs");
    vi.mocked(tauriGitPush).mockResolvedValue("done");
    vi.mocked(tauriGitPull).mockResolvedValue("done");
  });

  const dirtyStatus: GitStatus = {
    files: [
      { path: "src/main.rs", status: "M", additions: 0, deletions: 0, staged: false, has_unstaged: true, untracked: false },
      { path: "src/new.rs", status: "?", additions: 0, deletions: 0, staged: false, has_unstaged: false, untracked: true },
    ],
    current_diff: "",
  };

  it("lists changed files and stages an individual file", async () => {
    vi.mocked(tauriGitInfo).mockResolvedValue({ branch: "master", commits: [] });
    vi.mocked(tauriGitStatus).mockResolvedValue(dirtyStatus);
    render(<GitPanel />);

    expect(await screen.findByText("git.changes", { exact: false })).toBeInTheDocument();
    expect(screen.getByText("src/main.rs")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "git.stage src/main.rs" }));
    await waitFor(() => expect(tauriGitStage).toHaveBeenCalledWith(["src/main.rs"]));
  });

  it("marks fully staged files with an unstage action instead of stage", async () => {
    vi.mocked(tauriGitInfo).mockResolvedValue({ branch: "master", commits: [] });
    vi.mocked(tauriGitStatus).mockResolvedValue({
      files: [
        { path: "src/staged.rs", status: "M", additions: 0, deletions: 0, staged: true, has_unstaged: false, untracked: false },
      ],
      current_diff: "",
    });
    render(<GitPanel />);

    await screen.findByText("src/staged.rs");
    expect(screen.queryByRole("button", { name: "git.stage src/staged.rs" })).not.toBeInTheDocument();
    const unstage = screen.getByRole("button", { name: "git.unstage src/staged.rs" });
    fireEvent.click(unstage);
    await waitFor(() => expect(tauriGitUnstage).toHaveBeenCalledWith(["src/staged.rs"]));
  });

  it("expands and collapses the diff of a tracked file", async () => {
    vi.mocked(tauriGitInfo).mockResolvedValue({ branch: "master", commits: [] });
    vi.mocked(tauriGitStatus).mockResolvedValue(dirtyStatus);
    render(<GitPanel />);
    await screen.findByText("src/main.rs");

    fireEvent.click(screen.getByRole("button", { name: "git.showDiff src/main.rs" }));
    expect(await screen.findByText(/diff --git a\/src\/main\.rs/)).toBeInTheDocument();
    expect(tauriGitDiff).toHaveBeenCalledWith("src/main.rs");

    // untracked 文件没有 index diff，展开按钮禁用
    expect(screen.getByRole("button", { name: "git.showDiff src/new.rs" })).toBeDisabled();

    fireEvent.click(screen.getByRole("button", { name: "git.showDiff src/main.rs" }));
    expect(screen.queryByText(/diff --git a\/src\/main\.rs/)).not.toBeInTheDocument();
  });

  it("pushes and pulls from the header actions", async () => {
    vi.mocked(tauriGitInfo).mockResolvedValue({ branch: "master", commits: [] });
    render(<GitPanel />);

    fireEvent.click(await screen.findByRole("button", { name: "git.push" }));
    await waitFor(() => expect(tauriGitPush).toHaveBeenCalledTimes(1));

    fireEvent.click(screen.getByRole("button", { name: "git.pull" }));
    await waitFor(() => expect(tauriGitPull).toHaveBeenCalledTimes(1));
  });
});
