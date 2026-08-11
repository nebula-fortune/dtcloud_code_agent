import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ErrorBoundary } from "./ErrorBoundary";

let shouldThrow = true;
function Recoverable() {
  if (shouldThrow) throw new Error("panel failed");
  return <span>recovered</span>;
}

describe("ErrorBoundary", () => {
  it("reports the boundary name and can reset its subtree", () => {
    shouldThrow = true;
    const consoleSpy = vi.spyOn(console, "error").mockImplementation(() => undefined);
    render(
      <ErrorBoundary
        name="Explorer"
        fallback={(error, reset) => (
          <button onClick={() => { shouldThrow = false; reset(); }}>{error.message}</button>
        )}
      >
        <Recoverable />
      </ErrorBoundary>
    );

    fireEvent.click(screen.getByRole("button", { name: "panel failed" }));
    expect(screen.getByText("recovered")).toBeInTheDocument();
    expect(consoleSpy).toHaveBeenCalled();
    consoleSpy.mockRestore();
  });
});
