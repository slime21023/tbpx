import { defineConfig } from 'astro/config';

export default defineConfig({
  site: 'https://slime21023.github.io',
  base: '/tbpx',
  markdown: {
    shikiConfig: {
      themes: {
        light: 'github-light',
        dark: 'github-dark',
      },
    },
  },
});
