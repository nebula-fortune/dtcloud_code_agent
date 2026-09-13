import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import i18n from "../../i18n";
import { SettingsModalHost } from "./SettingsModalHost";

describe("SettingsModalHost", () => {
  beforeEach(async () => {
    await i18n.changeLanguage("zh-CN");
    localStorage.removeItem("dtcloud-language");
  });

  it("switches language and persists the choice", async () => {
    render(<SettingsModalHost open onClose={() => {}} />);
    expect(screen.getByRole("button", { name: "中文" })).toHaveAttribute("aria-pressed", "true");

    fireEvent.click(screen.getByRole("button", { name: "English" }));

    await waitFor(() => {
      expect(i18n.language).toBe("en-US");
      expect(document.documentElement.lang).toBe("en-US");
      expect(localStorage.getItem("dtcloud-language")).toBe("en-US");
    });
  });
});
