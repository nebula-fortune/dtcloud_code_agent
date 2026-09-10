import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { DiffText } from "./DiffText";

describe("DiffText", () => {
  it("colors added, removed and hunk header lines", () => {
    render(<DiffText text={"@@ -1,2 +1,3 @@\n context\n+added\n-removed"} />);
    const pre = screen.getByText("+added").closest("pre");
    expect(pre).not.toBeNull();
    const lines = Array.from(pre!.children) as HTMLElement[];
    expect(lines).toHaveLength(4);
    expect(lines[0]).toHaveClass("text-primary");
    expect(lines[1]).toHaveClass("text-content-2");
    expect(lines[2]).toHaveClass("text-success");
    expect(lines[3]).toHaveClass("text-danger");
  });

  it("renders the empty placeholder when text is blank", () => {
    render(<DiffText text="" empty={<p>暂无变更</p>} />);
    expect(screen.getByText("暂无变更")).toBeInTheDocument();
  });

  it("wraps long lines only in wrap mode", () => {
    const { rerender } = render(<DiffText text="+a" />);
    expect(screen.getByText("+a").closest("pre")).toHaveClass("whitespace-pre");
    rerender(<DiffText text="+a" wrap />);
    expect(screen.getByText("+a").closest("pre")).toHaveClass("whitespace-pre-wrap");
  });
});
