import { useRef } from "react";
import { render } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { useInert } from "./useInert";

function Harness({ active }: { active: boolean }) {
  const ref = useRef<HTMLDivElement>(null);
  useInert(ref, active);
  return (
    <div ref={ref}>
      <button type="button">背景按钮</button>
    </div>
  );
}

describe("useInert", () => {
  it("active 时设置 inert + aria-hidden，失活时移除", () => {
    const { container, rerender } = render(<Harness active={false} />);
    const el = container.firstElementChild as HTMLElement;
    expect(el.hasAttribute("inert")).toBe(false);
    expect(el.hasAttribute("aria-hidden")).toBe(false);

    rerender(<Harness active={true} />);
    expect(el.hasAttribute("inert")).toBe(true);
    expect(el).toHaveAttribute("aria-hidden", "true");

    rerender(<Harness active={false} />);
    expect(el.hasAttribute("inert")).toBe(false);
    expect(el.hasAttribute("aria-hidden")).toBe(false);
  });
});
