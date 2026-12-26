// `--hidden` start (4750aa9): a page that was never on screen isn't marked seen. The shown run proves the guard isn't always skipping.
import { launch, check, done, appArgs, showTestDeal } from './wd.mjs'

const rafWithin1s = `const cb = arguments[arguments.length - 1]
  requestAnimationFrame(() => cb(true)); setTimeout(() => cb(false), 1000)`

for (const hidden of [true, false]) {
  const tag = hidden ? '[--hidden]' : '[shown]'
  const app = await launch(hidden ? [...appArgs, '--hidden'] : appArgs.filter(a => a !== '--hidden'))
  try {
    await showTestDeal(app)
    const vis = await app.exec('return { hidden: document.hidden, visibilityState: document.visibilityState, page: state.page }')
    check(`${tag} document.hidden`, vis.hidden === hidden, vis)
    const raf = await app.execAsync(rafWithin1s)
    check(`${tag} requestAnimationFrame runs within 1s`, raf === !hidden, raf)

    // The tray's "Free now" path: leave a seen-tracked page for 'free'
    await app.execAsync(rafWithin1s)
    const shown = await app.exec('return state.pageShown')
    check(`${tag} state.pageShown on deals`, shown === !hidden, shown)
    const after = await app.exec('navigate("free"); return state.seen.deals')
    check(`${tag} navigate('free') ${hidden ? 'keeps' : 'records'} state.seen.deals`,
      after.length === 1 && after[0] === (hidden ? 'e2e-sentinel' : 'e2e-deal'), after)
  } finally {
    await app.quit()
  }
}
done()
