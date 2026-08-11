import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ErrorBoundary } from "./ErrorBoundary";

function Broken({ message = "render failed" }: { message?: string }): never {
  throw new Error(message);
}

describe("ErrorBoundary", () => {
  it("keeps a render failure inside the fallback", () => {
    const consoleSpy = vi.spyOn(console, "error").mockImplementation(() => undefined);
    render(<ErrorBoundary><Broken /></ErrorBoundary>);

    expect(screen.getByRole("heading", { name: "出错了" })).toBeInTheDocument();
    expect(screen.getByText("render failed")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "重新加载" })).toBeInTheDocument();
    consoleSpy.mockRestore();
  });
});
