/** @type {import('tailwindcss').Config} */
export default {
  darkMode: 'class',
  content: [
    "./index.html",
    "./src/**/*.{js,ts,jsx,tsx}",
  ],
  theme: {
    extend: {
      colors: {
        pearl: {
          DEFAULT: '#E8EAEE',
          warm: '#F6EEE0',
          glass: 'rgba(255, 255, 255, 0.36)',
          card: 'rgba(255, 255, 255, 0.78)',
          elevated: 'rgba(255, 255, 255, 0.90)',
        },
        obsidian: {
          DEFAULT: '#111317',
          soft: '#181A20',
          pill: 'rgba(24, 25, 29, 0.92)',
          muted: '#262932',
        },
        ink: {
          DEFAULT: 'rgb(var(--ink) / <alpha-value>)',
          muted: 'rgb(var(--ink-muted) / <alpha-value>)',
          subtle: 'rgb(var(--ink-subtle) / <alpha-value>)',
        },
        icy: {
          DEFAULT: '#38BDF8',
          soft: 'rgba(56, 189, 248, 0.16)',
          deep: '#0071A4',
        },
      },
      fontFamily: {
        sans: ['Inter', 'system-ui', '-apple-system', 'Segoe UI', 'sans-serif'],
        mono: ['JetBrains Mono', 'Fira Code', 'Consolas', 'monospace'],
      },
      borderRadius: {
        shell: '28px',
        bento: '22px',
        inner: '14px',
      },
      boxShadow: {
        'spatial-shell': '0 28px 70px -18px rgba(17, 19, 23, 0.16), 0 4px 18px rgba(17, 19, 23, 0.06), inset 0 1px 0 rgba(255, 255, 255, 0.92)',
        'glass-card': '0 10px 30px -12px rgba(17, 19, 23, 0.09), inset 0 1px 0 rgba(255, 255, 255, 0.95)',
        'obsidian-card': '0 16px 36px -12px rgba(17, 19, 23, 0.35), inset 0 1px 0 rgba(255, 255, 255, 0.12)',
        'island': '0 14px 34px -8px rgba(17, 19, 23, 0.38), inset 0 1px 0 rgba(255, 255, 255, 0.18)',
        'composer': '0 16px 34px -10px rgba(17, 19, 23, 0.32), inset 0 1px 0 rgba(255, 255, 255, 0.16)',
      },
    },
  },
  plugins: [],
};
