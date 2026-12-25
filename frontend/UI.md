# Design

The website follows Silicon Accounts: the same components, type, spacing and voice, so the two feel like one product.

- **Components.** `@teamofsilicons/silicon-ui` from npm, pinned in `package.json`, imported one component at a time and compiled with the site (`transpilePackages`). There are no copied component files. Its MIT licence is published at `/licenses/silicon-ui.txt`.
- **Theme.** `<html>` carries `data-theme` and `data-corners`. `public/boot.js` sets the theme before the first paint, from `localStorage['silicon-browser:theme']` or the device. `src/styles/global.css` holds the few tokens which Silicon UI does not have.
- **Type.** Allo, self-hosted (`public/fonts`, OFL). Its version is part of the file name, because fonts are cached for a year.
- **Pictures.** The horizon behind the first screen is drawn by the scripts in `scripts/art` and saved as `public/art/horizon-{day,night}-v1.webp`. The windows and cards on the public pages are HTML, so they stay sharp and follow the theme.
- **Dashboard.** Navigation on the left, one page box on the right, content aligned with the page title. Lists are rows, not cards. The black button is the one main action of a page. Status is always a word next to its mark, never a colour alone.
- **Words.** Short and plain: say what happens. Everything is in English, with dates such as "24 Dec, 10:11".
- **CSP.** Silicon UI writes styles while running, so the policy allows inline styles. Scripts stay `script-src 'self'`: `scripts/check-export.mjs` fails the build on any inline script or event handler. Public pages load no framework script (`unstable_runtimeJS: false`); what little they need is in `public/site.js`.
- **Shared picture.** `public/og.png` (1200 × 630) is a screenshot of the home page's first screen. Take it again when that screen changes.
