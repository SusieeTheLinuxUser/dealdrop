# UI: window, themes, errors, redraws

Read this before you change `renderer/`. To see a change without the app, use the browser preview with fake data: [tools/preview/README.md](../tools/preview/README.md) lists its flags.

## Window

- **It has no OS frame.** Edges and corners are our own `.rz` handles, which call `startResizeDragging` (permission `core:window:allow-start-resize-dragging`). Corners are bigger than edges, so they win.
- **It is transparent.** `main.rs` builds it with `.transparent(true)`, `html` and `body` stay transparent, and only `#app` paints the background. `#app` also gets the round corners (`data-round="on"`). A background colour on `body` fills the whole window and makes the corners square again. macOS needs `macos-private-api` for this (`Cargo.toml` and `tauri.conf.json`).
- The smallest size is 570×420. When the content doesn't fit, it scrolls up and down only. **Never add sideways scrolling;** shrink the sidebar (its `clamp()` width) instead.
- `renderer/logo.png` is a copy of `src-tauri/icons/64x64.png`, the same art as the tray icon. Change both together.
- Fonts are bundled in `renderer/fonts/` with their licences: DM Sans and DM Mono, Latin letters only. Never load them from a font CDN: the webview must not contact third parties.

## Errors

- When something fails, the sidebar shows a red "Something went wrong" box with a **Copy error** button (`renderErrors`, `copyError`). It sits below the accounts and above the navigation. **Never print the raw error text in the sidebar.** When all is well, nothing shows.
- A wishlist that fails is also explained on the Wishlist page, above the list.

## Accounts

- A sidebar row shows the store avatar (Steam, GOG) or the store logo (`logo`, `LOGO_PATH`; from simple-icons, CC0).
- Clicking it opens `Acct.profile_url` through `open_in_app`: the Steam app if it's installed, else the browser. Epic has no public profile page, so it opens the account page.

## Themes

- A theme is a set of CSS variables under `html[data-theme="…"]` in `style.css`, plus an entry in `BASE_THEMES` or `SALE_THEMES` in `app.js`. `selfcheck.mjs` checks that both exist. `midnight` is the `:root` default and has no block of its own.
- **A new base theme also needs its colour dots for the first-run guide:** `.<key>-0` and `.<key>-1` in `onboarding.css`. No test checks this.
- Sale themes (`nextTheme`, `syncSaleTheme`):
  - A sale with a theme switches to it once and writes that down in `lastSaleTheme`. If the user then picks another theme, their pick stays, also after a restart.
  - When the sale ends, the theme goes back to `baseTheme`.
  - A sale without a theme (key `steam-sale`) and a failed sale check both change nothing.
- The falling effects (`startFx`, canvas `#fx`) respect `prefers-reduced-motion` and the `effects` setting.

## Redraws and saved state

- A poll redraws the open page. Before any redraw, ask `deferRedraw()`: an open price-target editor would lose what the user typed. The redraw then waits until the editor closes. A poll leaves the Settings page alone, apart from its accounts and theme list.
- Settings are saved through `persistSettings`, which shows a failed save in the error box. Only the first-run guide saves by itself, so it can stay open and say what went wrong.
- A page's "New" tags are cleared when the user leaves it or hides the window (`markSeen`), and only if it was really on screen. `state.pageShown` is set from `requestAnimationFrame`, which doesn't run in a hidden window.
- After a restart a failed store has no cached rows. Keep its saved sale and wishlist IDs until it answers, or all its old discounts will look new. `salesSeenIds` matches the store names in `run_poll` errors.
- `renderer/api.js` is the only bridge to backend commands. `app.js` calls just two Tauri APIs itself: resizing the window and reading the app version.
- `selfcheck.mjs` cuts functions out of `app.js` by their text (`between`). Renaming or moving one can break it.

## Remote text and links

- Put every remote string through `escHtml` before it goes into `innerHTML`, attribute values too.
- The CSP (the page's security policy) blocks inline handlers such as `onclick=` and `onerror=`. Use listeners. One global `error` listener swaps broken images.
- Links are `<a data-href="https://…">` with an address written in our code. One click listener opens them through `open_url`.
