/** @type {import('tailwindcss').Config} */
export default {
  content: ["./index.html", "./src/**/*.{ts,tsx}"],
  // The theme follows `html.classList`. Dark is the default; when the user
  // picks light in Settings the `dark` class leaves the root and Tailwind's
  // `dark:` modifiers stop applying.
  darkMode: "class",
  theme: {
    extend: {
      colors: {
        // (Redesign F1) Turquoise accent #35CDB2 (= brand-500). It used to be
        // green #1ea45d; the "success" green still lives in emerald-*.
        brand: {
          50:  "#eefcf9",
          100: "#d3f7ef",
          200: "#a6eedf",
          300: "#6fe0cb",
          400: "#48d4bb",
          500: "#35cdb2",
          600: "#22a893",
          700: "#1d8778",
          800: "#1c6b61",
          900: "#1a5850",
          950: "#0c3330",
        },
        // (8.4.x) Neutral graphite instead of Tailwind's bluish grey: the
        // fixed `slate-*` classes across the app follow the new dark mode
        // without touching each component (the light theme overrides them by
        // class in globals.css). Same lightness per shade, without the blue.
        slate: {
          50:  "#f5f5f7",
          100: "#ededf0",
          200: "#e0e0e4",
          300: "#c4c4c8",
          400: "#a1a1a6",
          500: "#7a7a80",
          600: "#5a5a5f",
          700: "#3a3a3c",
          800: "#2c2c2e",
          900: "#1c1c1e",
          950: "#0e0e10",
        },
        // (Redesign F1) Design-system tokens. The values are CSS variables in
        // globals.css (with an `html.light` variant), so the light theme
        // adapts without per-class overrides.
        sf: {
          bg:      "rgb(var(--sf-bg) / <alpha-value>)",
          surface: "rgb(var(--sf-surface) / <alpha-value>)",
          raised:  "rgb(var(--sf-raised) / <alpha-value>)",
          // (8.4.x) In dark mode borders are translucent white:
          // `--sf-border-alpha` multiplies the requested opacity (/60, /70…).
          border:  "rgb(var(--sf-border) / calc(<alpha-value> * var(--sf-border-alpha, 1)))",
          // (8.4.x) Sidebar and top bar (#232325 in dark mode).
          sidebar: "rgb(var(--sf-sidebar) / <alpha-value>)",
          text:    "rgb(var(--sf-text) / <alpha-value>)",
          muted:   "rgb(var(--sf-muted) / <alpha-value>)",
          accent:  "rgb(var(--sf-accent) / <alpha-value>)",
          warning: "rgb(var(--sf-warning) / <alpha-value>)",
        },
      },
      fontFamily: {
        sans: ['Inter', 'system-ui', '-apple-system', 'sans-serif'],
      },
      width: {
        "sidebar-collapsed": "68px",
        "sidebar-expanded": "232px",
      },
      animation: {
        "fade-in": "fadeIn 0.25s ease-out",
        "pulse-ring": "pulseRing 1.8s cubic-bezier(0.4, 0, 0.6, 1) infinite",
      },
      keyframes: {
        fadeIn: {
          from: { opacity: "0", transform: "translateY(6px)" },
          to:   { opacity: "1", transform: "translateY(0)" },
        },
        pulseRing: {
          "0%":   { transform: "scale(0.8)", opacity: "0.8" },
          "100%": { transform: "scale(1.8)", opacity: "0" },
        },
      },
    },
  },
  plugins: [],
};
