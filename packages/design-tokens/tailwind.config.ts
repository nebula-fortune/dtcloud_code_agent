import type { Config } from "tailwindcss";

export default {
  content: [],
  theme: {
    extend: {
      colors: {
        primary: {
          DEFAULT: "#71639e",
          hover: "#5e5288",
          light: "rgba(113, 99, 158, 0.12)",
        },
        success: "#28a745",
        warning: "#ffac00",
        danger: "#dc3545",
        info: "#17a2b8",
        base: "var(--bg-base)",
        surface: "var(--bg-primary)",
        "surface-2": "var(--bg-secondary)",
        "surface-3": "var(--bg-tertiary)",
        border: "var(--border)",
        content: "var(--text-primary)",
        "content-2": "var(--text-secondary)",
        muted: "var(--text-muted)",
      },
      borderRadius: {
        DEFAULT: "4px",
        sm: "4px",
        md: "6px",
        lg: "8px",
      },
      fontFamily: {
        sans: ["var(--font-sans)"],
        mono: ["var(--font-mono)"],
      },
      boxShadow: {
        sm: "var(--shadow-sm)",
        md: "var(--shadow-md)",
      },
    },
  },
  plugins: [],
} satisfies Config;
