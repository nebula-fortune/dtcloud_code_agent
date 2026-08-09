import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { onReviewEvent, tauriCodeReview } from "../../lib/tauri";
import { ReviewPanel } from "./ReviewPanel";

vi.mock("../../lib/tauri", () => ({
  onReviewEvent: vi.fn(),
  tauriCodeReview: vi.fn(),
}));

describe("ReviewPanel", () => {
  beforeEach(() => {
    vi.mocked(onReviewEvent).mockReset();
    vi.mocked(tauriCodeReview).mockReset();
    vi.mocked(onReviewEvent).mockResolvedValue(vi.fn());
    vi.mocked(tauriCodeReview).mockResolvedValue(undefined);
  });

  it("reviews only files from the completed turn", async () => {
    render(<ReviewPanel paths={["src/agent.rs", "src/git.rs"]} />);

    expect(screen.getByText("review.scope")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "review.start" }));

    await waitFor(() => {
      expect(tauriCodeReview).toHaveBeenCalledWith(["src/agent.rs", "src/git.rs"]);
    });
  });
});
