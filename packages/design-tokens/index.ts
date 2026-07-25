import tokens from "./tokens.json";

export const brand = tokens.brand;
export const semantic = tokens.semantic;
export const darkTheme = tokens.dark;
export const lightTheme = tokens.light;
export const typography = tokens.typography;
export const radius = tokens.radius;
export const spacing = tokens.spacing;
export const shadow = tokens.shadow;
export const motion = tokens.motion;
export const zIndex = tokens.zIndex;
export const tuiColors = tokens.tui;
export type Theme = "dark" | "light";
export type ColorMode = Theme;

/**
 * Resolve a theme-aware CSS variable reference.
 * Usage: themeVar('bgSurface', theme) → 'var(--bg-surface)'
 */
export function themeVar(key: string, _theme?: Theme): string {
  const map: Record<string, string> = {
    bgBase: "--bg-base",
    bgSurface: "--bg-surface",
    bgSurface2: "--bg-surface-2",
    bgSurface3: "--bg-surface-3",
    bgSurface4: "--bg-surface-4",
    border1: "--border-1",
    border2: "--border-2",
    border3: "--border-3",
    content1: "--content-1",
    content2: "--content-2",
    content3: "--content-3",
    content4: "--content-4",
    brand: "--color-brand",
    success: "--color-success",
    warning: "--color-warning",
    danger: "--color-danger",
    info: "--color-info",
  };
  return `var(${map[key] ?? `--${key}`})`;
}

/**
 * Get TUI RGB color tuple for the given theme.
 */
export function tuiRgb(name: string, theme: Theme = "dark"): string {
  const palette = theme === "dark" ? tuiColors.dark : tuiColors.light;
  return (palette as Record<string, string>)[name] ?? "255, 255, 255";
}
