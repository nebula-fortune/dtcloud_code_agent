import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { ToastProvider } from "./Toast";
import { useToast } from "./useToast";

function Trigger() {
  const { toast } = useToast();
  return <button onClick={() => toast("Saved", "success")}>Notify</button>;
}

describe("ToastProvider", () => {
  it("merges repeated messages and supports manual dismissal", () => {
    render(<ToastProvider><Trigger /></ToastProvider>);
    fireEvent.click(screen.getByRole("button", { name: "Notify" }));
    fireEvent.click(screen.getByRole("button", { name: "Notify" }));

    expect(screen.getAllByText("Saved")).toHaveLength(1);
    // × 是纯装饰符号（aria-hidden 拆成独立节点），断言可见的计数部分
    expect(screen.getByText("2")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "common.close" }));
    expect(screen.queryByText("Saved")).not.toBeInTheDocument();
  });
});
