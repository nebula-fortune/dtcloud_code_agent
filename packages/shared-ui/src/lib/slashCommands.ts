import catalogJson from "../data/slash_commands.json";

export type SlashCommandClient = "desktop" | "web" | "tui" | "repl";

export interface SlashCommandDefinition {
  name: string;
  aliases: string[];
  usage: string;
  descriptionZh: string;
  descriptionEn: string;
  clients: SlashCommandClient[];
}

export const SLASH_COMMANDS = catalogJson as SlashCommandDefinition[];

export function slashCommandsFor(client: SlashCommandClient): SlashCommandDefinition[] {
  return SLASH_COMMANDS.filter((command) => command.clients.includes(client));
}

export function slashCommandDescription(command: SlashCommandDefinition, language: string): string {
  return language.toLowerCase().startsWith("zh") ? command.descriptionZh : command.descriptionEn;
}

export function formatSlashCommandHelp(client: SlashCommandClient, language: string): string {
  return slashCommandsFor(client)
    .map((command) => `- \`${command.usage}\` - ${slashCommandDescription(command, language)}`)
    .join("\n");
}
