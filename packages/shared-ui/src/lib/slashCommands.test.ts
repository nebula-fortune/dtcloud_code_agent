import { describe, expect, it } from "vitest";
import {
  SLASH_COMMANDS,
  formatSlashCommandHelp,
  slashCommandDescription,
  slashCommandsFor,
  type SlashCommandDefinition,
} from "./slashCommands";

describe("slash command catalog", () => {
  it("is a non-empty catalog with complete definitions", () => {
    expect(SLASH_COMMANDS.length).toBeGreaterThan(0);
    for (const command of SLASH_COMMANDS) {
      expect(command.name, "name required").toBeTruthy();
      expect(command.usage, "usage required").toBeTruthy();
      expect(command.descriptionZh, "zh description required").toBeTruthy();
      expect(command.descriptionEn, "en description required").toBeTruthy();
      expect(command.clients.length, "at least one client").toBeGreaterThan(0);
    }
  });

  it("names are unique", () => {
    const names = SLASH_COMMANDS.map((command: SlashCommandDefinition) => command.name);
    expect(new Set(names).size).toBe(names.length);
  });
});

describe("slashCommandsFor", () => {
  it("filters strictly by client membership", () => {
    for (const client of ["desktop", "web", "tui", "repl"] as const) {
      const subset = slashCommandsFor(client);
      expect(subset.length).toBeGreaterThan(0);
      for (const command of subset) {
        expect(command.clients).toContain(client);
      }
    }
  });
});

describe("slashCommandDescription", () => {
  it("picks zh for Chinese locales and en otherwise", () => {
    const command = SLASH_COMMANDS[0]!;
    expect(slashCommandDescription(command, "zh-CN")).toBe(command.descriptionZh);
    expect(slashCommandDescription(command, "en-US")).toBe(command.descriptionEn);
  });
});

describe("formatSlashCommandHelp", () => {
  it("renders one usage line per client-visible command in both languages", () => {
    for (const language of ["zh-CN", "en-US"]) {
      const help = formatSlashCommandHelp("desktop", language);
      const expected = slashCommandsFor("desktop").length;
      expect(help.split("\n")).toHaveLength(expected);
      for (const command of slashCommandsFor("desktop")) {
        expect(help).toContain(`- \`${command.usage}\``);
      }
    }
  });
});
