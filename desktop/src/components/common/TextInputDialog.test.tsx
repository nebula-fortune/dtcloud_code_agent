import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { TextInputDialog } from "./TextInputDialog";

describe("TextInputDialog", () => {
  it("validates before submitting and supports Escape", async () => {
    const onSubmit = vi.fn();
    const onCancel = vi.fn();
    render(
      <TextInputDialog
        title="New file"
        label="Name"
        submitLabel="Create"
        validate={(value) => value.includes("/") ? "Invalid name" : null}
        onSubmit={onSubmit}
        onCancel={onCancel}
      />,
    );

    fireEvent.change(screen.getByRole("textbox", { name: "Name" }), { target: { value: "bad/name" } });
    fireEvent.click(screen.getByRole("button", { name: "Create" }));
    expect(screen.getByRole("alert")).toHaveTextContent("Invalid name");
    expect(onSubmit).not.toHaveBeenCalled();

    fireEvent.change(screen.getByRole("textbox", { name: "Name" }), { target: { value: "good.ts" } });
    fireEvent.click(screen.getByRole("button", { name: "Create" }));
    await waitFor(() => expect(onSubmit).toHaveBeenCalledWith("good.ts"));

    fireEvent.keyDown(window, { key: "Escape" });
    expect(onCancel).toHaveBeenCalledOnce();
  });
});
