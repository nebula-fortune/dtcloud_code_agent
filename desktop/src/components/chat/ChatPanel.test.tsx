import { fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { useChat } from "../../hooks/useChat";
import { ChatPanel } from "./ChatPanel";

vi.mock("../../hooks/useChat");

describe("ChatPanel queue preview", () => {
  const removeFromQueue = vi.fn();

  beforeEach(() => {
    removeFromQueue.mockReset();
    vi.mocked(useChat).mockReturnValue({
      messages: [],
      streaming: true,
      currentAssistant: "",
      reasoning: "",
      toolAnnotations: [],
      elapsed: 2,
      formatElapsed: () => "00:02",
      pendingQueue: ["检查 API", "运行测试"],
      removeFromQueue,
      send: vi.fn(),
      stop: vi.fn(),
    });
  });

  it("shows queued messages and lets the user remove one", () => {
    render(<ChatPanel />);

    const queue = screen.getByRole("region", { name: "chat.queue.ariaLabel" });
    expect(queue).toHaveTextContent("检查 API");
    expect(queue).toHaveTextContent("运行测试");

    const removeButtons = screen.getAllByRole("button", { name: "chat.queue.remove" });
    fireEvent.click(removeButtons[1]!);
    expect(removeFromQueue).toHaveBeenCalledWith(1);
  });
});
