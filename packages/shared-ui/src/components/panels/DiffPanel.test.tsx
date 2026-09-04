import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { DiffPanel, type DiffTransport } from "./DiffPanel";
import type { GitDiscardResult, GitStatus } from "../../types/git";

const STATUS: GitStatus = {
  files: [
    { path: "src/agent.rs", status: "M", additions: 0, deletions: 0, staged: false, has_unstaged: true, untracked: false },
    { path: "src/untracked.rs", status: "?", additions: 0, deletions: 0, staged: false, has_unstaged: false, untracked: true },
  ],
  current_diff: "",
};

function makeTransport(overrides: Partial<DiffTransport> = {}): DiffTransport {
  return {
    status: vi.fn().mockResolvedValue(STATUS),
    diff: vi.fn().mockResolvedValue("+turn change"),
    stage: vi.fn().mockResolvedValue(undefined),
    discard: vi.fn().mockResolvedValue({ restored: ["src/agent.rs"], deleted_untracked: [] } satisfies GitDiscardResult),
    ...overrides,
  };
}

describe("DiffPanel", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("renders files, colors diff lines and prefers turn files", async () => {
    const transport = makeTransport();
    render(<DiffPanel transport={transport} preferredPaths={["src/agent.rs"]} />);

    expect(await screen.findByText("src/agent.rs")).toBeInTheDocument();
    await waitFor(() => expect(transport.diff).toHaveBeenCalledWith("src/agent.rs"));
    expect(await screen.findByText("+turn change")).toBeInTheDocument();
    expect(document.querySelector("pre div.text-success")).not.toBeNull();
  });

  it("stages a single file from the row action", async () => {
    const transport = makeTransport();
    render(<DiffPanel transport={transport} />);

    const accept = await screen.findByRole("button", { name: "接受 src/agent.rs" });
    fireEvent.click(accept);
    await waitFor(() => expect(transport.stage).toHaveBeenCalledWith(["src/agent.rs"]));
  });

  it("confirms before discarding and reports restored counts via turn actions", async () => {
    const transport = makeTransport();
    render(<DiffPanel transport={transport} preferredPaths={["src/agent.rs"]} enableTurnActions />);

    fireEvent.click(await screen.findByRole("button", { name: "撤销本轮" }));
    const dialog = await screen.findByRole("dialog");
    expect(dialog).toHaveTextContent("src/agent.rs");
    fireEvent.click(screen.getByRole("button", { name: "确认丢弃" }));
    await waitFor(() => expect(transport.discard).toHaveBeenCalledWith(["src/agent.rs"]));
  });

  it("hides turn scope actions when disabled (webui default off 可选)", async () => {
    const transport = makeTransport();
    render(<DiffPanel transport={transport} preferredPaths={["src/agent.rs"]} />);
    await screen.findByText("src/agent.rs");
    expect(screen.queryByRole("button", { name: "接受本轮" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "撤销本轮" })).not.toBeInTheDocument();
  });

  it("surfaces diff fetch failures instead of showing an empty diff", async () => {
    const transport = makeTransport({ diff: vi.fn().mockRejectedValue(new Error("git offline")) });
    render(<DiffPanel transport={transport} />);

    expect(await screen.findByRole("alert")).toHaveTextContent("git offline");
    expect(screen.queryByText("选择文件查看 diff")).not.toBeInTheDocument();
  });
});
