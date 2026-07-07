/** @type {import('tailwindcss').Config} */
export default {
  content: ['./index.html', './src/**/*.{js,ts,jsx,tsx}'],
  theme: {
    extend: {
      colors: {
        bg: '#1a1a2e',
        surface: '#16213e',
        accent: '#e94560',
        accent2: '#0f3460',
        text: '#e0e0e0',
        muted: '#888',
      },
    },
  },
  plugins: [],
};
