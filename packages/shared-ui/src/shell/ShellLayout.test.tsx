import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { ShellLayout } from "./ShellLayout";

const slot = (id: string) => <div data-testid={id}>{id}</div>;

describe("ShellLayout", () => {
  it("renders every provided slot in shell order", () => {
    const { container } = render(
      <ShellLayout
        titleBar={slot("title")}
        activityBar={slot("activity")}
        sidebarBackdrop={slot("backdrop")}
        sidebar={slot("sidebar")}
        main={slot("main")}
        bottomPanel={slot("bottom")}
        statusBar={slot("status")}
        overlays={slot("overlays")}
      />,
    );
    for (const id of ["title", "activity", "backdrop", "sidebar", "main", "bottom", "status", "overlays"]) {
      expect(screen.getByTestId(id)).toBeInTheDocument();
    }
    // 结构与 class 对齐 webui App.tsx 现状，两端样式表继续生效
    const root = container.firstElementChild;
    expect(root).toHaveClass("flex", "flex-col", "h-full", "bg-base");
    expect(screen.getByRole("main")).toHaveClass("flex", "flex-1", "min-w-0", "min-h-0", "flex-col");
  });

  it("hides omitted slots", () => {
    render(<ShellLayout main={slot("main")} />);
    expect(screen.getByTestId("main")).toBeInTheDocument();
    for (const id of ["title", "activity", "backdrop", "sidebar", "bottom", "status", "overlays"]) {
      expect(screen.queryByTestId(id)).not.toBeInTheDocument();
    }
  });

  it("does not render the backdrop without a sidebar", () => {
    render(<ShellLayout sidebarBackdrop={slot("backdrop")} main={slot("main")} />);
    expect(screen.queryByTestId("backdrop")).not.toBeInTheDocument();
  });
});
