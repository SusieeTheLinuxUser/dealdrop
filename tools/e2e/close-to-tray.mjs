// Closing the window to the tray (the titlebar X → window_close → hide) fires `visibilitychange` in WebKitGTK,
// so the open page's "New" tags are marked seen (app.js visibilitychange listener).
import { launch, check, done, appArgs, showTestDeal } from './wd.mjs'

const rafWithin1s = `const cb = arguments[arguments.length - 1]
  requestAnimationFrame(() => cb(true)); setTimeout(() => cb(false), 1000)`

const app = await launch(appArgs.filter(a => a !== '--hidden'))
try {
  await showTestDeal(app)
  await app.execAsync(rafWithin1s)
  check('deals page is on screen', await app.exec('return state.pageShown && !document.hidden'), null)
  await app.exec('window.__events = []; document.addEventListener("visibilitychange", () => window.__events.push(document.hidden))')
  await app.exec('return window.api.close()')
  const hidden = await app.waitFor('return document.hidden && "hidden"', 5000).catch(() => false)
  check('closing to the tray makes document.hidden true', hidden === 'hidden', await app.exec('return { hidden: document.hidden, events: window.__events }'))
  const seen = await app.exec('return { ids: state.seen.deals, pageShown: state.pageShown }')
  check('…and marks the open page seen', seen.ids.length === 1 && seen.ids[0] === 'e2e-deal' && !seen.pageShown, seen)
} finally {
  await app.quit()
}
done()
