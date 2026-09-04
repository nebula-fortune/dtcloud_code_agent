import { render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { GitPanel } from "./GitPanel";
import { httpGitTransport } from "../../lib/panelApi";
import type { GitStatus } from "@dtcloud/shared-ui/types/git";

// 薄壳只负责接线：HTTP transport 注入共享面板（面板行为已在 shared-ui 覆盖）
vi.mock("../../lib/panelApi", () => ({
  httpGitTransport: {
    info: vi.fn().mockResolvedValue({ branch: "master", commits: [] }),
    status: vi.fn().mockResolvedValue({
      files: [{ path: "src/a.ts", status: "M", additions: 0, deletions: 0, staged: false, has_unstaged: true, untracked: false }],
      current_diff: "",
    } satisfies GitStatus),
    diff: vi.fn(),
    stage: vi.fn(),
    unstage: vi.fn(),
    discard: vi.fn(),
    commit: vi.fn(),
    // webui 不提供 push/pull：对应按钮不渲染
  },
}));

describe("webui GitPanel shell", () => {
  it("renders the shared panel over the HTTP transport", async () => {
    render(<GitPanel />);

    expect(await screen.findByText("master")).toBeInTheDocument();
    expect(screen.getByText("src/a.ts")).toBeInTheDocument();
    await waitFor(() => expect(httpGitTransport.info).toHaveBeenCalledOnce());
    // push/pull 未提供（网络凭证不走 HTTP），按钮不应出现
    expect(screen.queryByTitle("推送")).not.toBeInTheDocument();
    expect(screen.queryByTitle("拉取")).not.toBeInTheDocument();
  });
});
