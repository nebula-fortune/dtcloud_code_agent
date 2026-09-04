import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { GitPanel, type GitTransport } from "./GitPanel";
import type { GitDiscardResult, GitInfo, GitStatus } from "../../types/git";

const INFO: GitInfo = { branch: "master", commits: [{ hash: "a1b2c3d4e5", message: "init", author: " tester", date: "1小时前" }] };

function statusOf(files: Array<{ path: string; status: string; staged?: boolean; hasUnstaged?: boolean; untracked?: boolean }>): GitStatus {
  return {
    files: files.map((f) => ({
      path: f.path,
      status: f.status,
      additions: 0,
      deletions: 0,
      staged: f.staged ?? false,
      has_unstaged: f.hasUnstaged ?? false,
      untracked: f.untracked ?? false,
    })),
    current_diff: "",
  };
}

function makeTransport(overrides: Partial<GitTransport> = {}): GitTransport {
  return {
    info: vi.fn().mockResolvedValue(INFO),
    // main.rs = 工作区已修改未暂存（显示 + 暂存按钮）；new.rs = 未跟踪
    status: vi.fn().mockResolvedValue(statusOf([
      { path: "src/main.rs", status: "M", hasUnstaged: true },
      { path: "src/new.rs", status: "?", untracked: true },
    ])),
    diff: vi.fn().mockResolvedValue("+changed"),
    stage: vi.fn().mockResolvedValue(undefined),
    unstage: vi.fn().mockResolvedValue(undefined),
    discard: vi.fn().mockResolvedValue({ restored: [], deleted_untracked: [] } satisfies GitDiscardResult),
    commit: vi.fn().mockResolvedValue(undefined),
    ...overrides,
  };
}

describe("GitPanel", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("lists branch, changed files and expands the inline diff", async () => {
    const transport = makeTransport();
    render(<GitPanel transport={transport} />);

    expect(await screen.findByText("master")).toBeInTheDocument();
    expect(screen.getByText("src/main.rs")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "查看差异 src/main.rs" }));
    expect(await screen.findByText("+changed")).toBeInTheDocument();
    expect(transport.diff).toHaveBeenCalledWith("src/main.rs");
    // untracked 无 index diff，展开禁用
    expect(screen.getByRole("button", { name: "查看差异 src/new.rs" })).toBeDisabled();
  });

  it("stages an individual file and reloads", async () => {
    const transport = makeTransport();
    render(<GitPanel transport={transport} />);

    await screen.findByText("src/main.rs");
    fireEvent.click(screen.getByRole("button", { name: "暂存 src/main.rs" }));
    await waitFor(() => expect(transport.stage).toHaveBeenCalledWith(["src/main.rs"]));
    await waitFor(() => expect(transport.status).toHaveBeenCalledTimes(2));
  });

  it("commits staged content with Ctrl+Enter and clears the draft", async () => {
    const transport = makeTransport();
    render(<GitPanel transport={transport} />);
    const input = await screen.findByPlaceholderText(/提交信息/);

    fireEvent.change(input, { target: { value: "feat: panel" } });
    fireEvent.keyDown(input, { key: "Enter", ctrlKey: true });

    await waitFor(() => expect(transport.commit).toHaveBeenCalledWith("feat: panel"));
    await waitFor(() => expect(input).toHaveValue(""));
  });

  it("requires confirmation before discarding", async () => {
    const transport = makeTransport();
    render(<GitPanel transport={transport} />);
    await screen.findByText("src/main.rs");

    fireEvent.click(screen.getByRole("button", { name: "丢弃 src/main.rs" }));
    const dialog = await screen.findByRole("dialog");
    expect(dialog).toHaveTextContent("src/main.rs");
    fireEvent.click(screen.getByRole("button", { name: "删除" }));

    await waitFor(() => expect(transport.discard).toHaveBeenCalledWith(["src/main.rs"]));
  });

  it("hides push/pull when the transport does not provide them", async () => {
    const transport = makeTransport();
    render(<GitPanel transport={transport} />);
    await screen.findByText("master");
    expect(screen.queryByTitle("推送")).not.toBeInTheDocument();
    expect(screen.queryByTitle("拉取")).not.toBeInTheDocument();
  });

  it("shows push/pull and refreshes after pull when provided", async () => {
    const transport = makeTransport({
      push: vi.fn().mockResolvedValue("done"),
      pull: vi.fn().mockResolvedValue("done"),
    });
    render(<GitPanel transport={transport} />);
    await screen.findByText("master");

    fireEvent.click(screen.getByTitle("推送"));
    await waitFor(() => expect(transport.push).toHaveBeenCalledOnce());

    fireEvent.click(screen.getByTitle("拉取"));
    await waitFor(() => expect(transport.pull).toHaveBeenCalledOnce());
    // pull 改变本地状态，成功后立即刷新
    await waitFor(() => expect(transport.status).toHaveBeenCalledTimes(2));
  });

  it("surfaces load failures inline with a retry action", async () => {
    const transport = makeTransport({ info: vi.fn().mockRejectedValue(new Error("repository unavailable")) });
    render(<GitPanel transport={transport} />);

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("repository unavailable");
    expect(screen.getByRole("button", { name: "重试" })).toBeInTheDocument();
  });
});
