import dtcloudConfig from "../packages/design-tokens/tailwind.config";

/** @type {import('tailwindcss').Config} */
export default {
  ...dtcloudConfig,
  content: ["./index.html", "./src/**/*.{js,ts,jsx,tsx}"],
};
