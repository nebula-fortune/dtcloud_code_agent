import { act, fireEvent, render, renderHook, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ErrorBoundary } from "./ErrorBoundary";
import { LoadingSkeleton } from "./LoadingSkeleton";
import { useToastQueue } from "./Toast";

describe("shared feedback contracts", () => {
  it("resets an error boundary by remounting its children", () => {
    let shouldFail = true;
    function RecoverableChild() {
      if (shouldFail) throw new Error("broken");
      return <span>ready</span>;
    }
    const onError = vi.fn();
    const consoleError = vi.spyOn(console, "error").mockImplementation(() => {});
    render(
      <ErrorBoundary
        name="editor"
        onError={onError}
        fallback={(_, reset) => <button onClick={() => { shouldFail = false; reset(); }}>retry</button>}
      >
        <RecoverableChild />
      </ErrorBoundary>,
    );
    expect(screen.getByRole("button", { name: "retry" })).toBeInTheDocument();
    expect(onError).toHaveBeenCalledWith(expect.any(Error), expect.any(Object), "editor");
    fireEvent.click(screen.getByRole("button", { name: "retry" }));
    expect(screen.getByText("ready")).toBeInTheDocument();
    consoleError.mockRestore();
  });

  it("announces loading state accessibly", () => {
    render(<LoadingSkeleton message="Loading project" indicator={<span>...</span>} />);
    expect(screen.getByRole("status")).toHaveAttribute("aria-busy", "true");
    expect(screen.getByText("Loading project")).toBeInTheDocument();
  });

  it("deduplicates, pauses, resumes and dismisses toast items", () => {
    vi.useFakeTimers();
    const { result, unmount } = renderHook(() => useToastQueue(1000));
    act(() => {
      result.current.toast("Saved", "success");
      result.current.toast("Saved", "success");
    });
    expect(result.current.items[0]).toMatchObject({ message: "Saved", count: 2 });

    act(() => result.current.pause(1));
    act(() => vi.advanceTimersByTime(1000));
    expect(result.current.items).toHaveLength(1);
    act(() => result.current.resume(1));
    act(() => vi.advanceTimersByTime(1000));
    expect(result.current.items).toHaveLength(0);
    unmount();
    vi.useRealTimers();
  });
});
