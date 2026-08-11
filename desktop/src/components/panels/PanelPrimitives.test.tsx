import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { PanelHeader, PanelInput, PanelPrimaryButton } from "./PanelPrimitives";

describe("PanelPrimitives", () => {
  it("provides consistent labels and control semantics", () => {
    render(
      <div>
        <PanelHeader icon="agent" title="Agents" />
        <PanelInput placeholder="Agent name" />
        <PanelPrimaryButton>Create</PanelPrimaryButton>
      </div>,
    );

    expect(screen.getByRole("heading", { name: "Agents" })).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Agent name" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Create" })).toHaveAttribute("type", "button");
  });
});
