import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import vm from 'node:vm'

const app = readFileSync(new URL('../../renderer/app.js', import.meta.url), 'utf8')
const onboardingJs = readFileSync(new URL('../../renderer/onboarding.js', import.meta.url), 'utf8')
const onboardingCss = readFileSync(new URL('../../renderer/onboarding.css', import.meta.url), 'utf8')
function between (start, end) {
  const from = app.indexOf(start), to = app.indexOf(end, from)
  assert(from >= 0 && to > from, `Could not find ${start}`)
  return app.slice(from, to).trim()
}

const sales = app.match(/const SALES = \[[\s\S]*?\n\]/)?.[0]
const nextSale = app.match(/const next = (SALES\.find\(s => saleState\(s, now\) === 'upcoming'\))/)?.[1]
const liveLabel = app.match(/const isLive = (.+)/)?.[1]
assert(sales && nextSale && liveLabel, 'Could not find the sale data, the next-sale or the live-label expression')
const label = { textContent: '', setAttribute () {}, removeAttribute () {} }
const context = vm.createContext({ document: { getElementById: id => id.startsWith('page-') ? { querySelectorAll: () => [] } : label, querySelector: () => null }, URL })
vm.runInContext([
  sales,
  between('const DEFAULT_SETTINGS = {', '\nconst UI_PREFS_KEY'),
  between('const UI_PREFS_KEY', '\nconst initialUiPrefs'),
  'const initialUiPrefs = mergeUiPrefs(null)',
  between('const CLAIMED_KEY', '\nconst state = {'),
  between('const state = {', '\nlet shortcutsDialog'),
  between('function normalizeTitle (', '\nfunction announceStatus'),
  between('function storeKeyFor (', '\nconst gameStoreName'),
  between('function escHtml (', '\n// ─── Boot'),
  between('function seenIds (', '\nconst unseen'),
  between('function updateRefreshAge (', '\nfunction updateLastCheckedLabels'),
  between('const PAGE_SIZE', '\n// Rows for the first'),
  between('function wishlistEmptyMessage', '\nfunction renderWishlist'),
  between('function freeEmptyMessage', '\nfunction renderFreeGames'),
  between('const BASE_THEMES = {', '\nfunction applyTheme'),
  between('function nextTheme (', '\nfunction syncSaleTheme'),
  between('function wishlistLowestTag (', '\n// ─── Price targets'),
  between('const saleKey =', '\n// Live sale →'),
  between('function updateAfterCheck (', '\n// "Update to v'),
  between('const targetKey', '\nfunction wishlistTargetTag'),
  between('const nextIndex', '\n// Moves focus between'),
  between('const fmt$ =', '\n// CSP forbids inline onerror'),
  'globalThis.helpers = { SALES, state, filteredSorted, storeKeyFor, escHtml, updateRefreshAge, mergeUiPrefs, dealShops, parseClaimed, claimKey, pruneClaimed, claimsChanged, toggleClaimed, claimedLast, normalizeTitle, hiddenTitle, searchRank, parseSeen, newIds, mergeSeen, wishlistKey, seenIds, salesSeenIds, dealsSeenIds, wishlistSeenIds, PAGE_SIZE, pageSlice, nextTheme, targetKey, targetPrice, targetHit, parseTarget, protonTier, protonText, protonTag, nextIndex, fmt$, salePriceDescription, dataSig, timeLeft, endsFirst, endDateLabel, startDateLabel, saleDateLabel, saleMoment, saleState, daysToSale, fmtChecked, gameStoreName, STORE_DOMAINS, urlOnStoreDomain, cardLauncherOpen, srcIcon, wishlistLowestTag, saleKey, updateAfterCheck, offeredUpdate, wishlistEmptyMessage, freeEmptyMessage, freeSourceFailed, BASE_THEMES, SALE_THEMES }',
].join('\n'), context)

const h = context.helpers
assert.equal(JSON.stringify(h.state.settings.hidden), '[]')
assert.equal(h.escHtml(`<tag a="&">'`), '&lt;tag a=&quot;&amp;&quot;&gt;\'')
assert.equal(h.storeKeyFor('Steam'), 'steam')
assert.equal(h.storeKeyFor('Epic Games'), 'epic')
assert.equal(h.storeKeyFor('GOG Galaxy'), 'gog')
assert.equal(h.normalizeTitle('  The\t LONG  Way\nHome '), 'the long way home')
h.state.settings.hidden = ['hades']
assert.equal(h.hiddenTitle(' Hades '), true)
assert.equal(h.hiddenTitle('Control'), false)
assert.equal(h.hiddenTitle('hades ii', ['Hades  II']), true)

const games = ['Portal Knights', 'Super Portal', 'portal', 'Hades', 'The  PORTAL  2'].map(title => ({ title }))
assert.equal(JSON.stringify(h.searchRank(games, ' PORTAL ').map(g => g.title)), '["Portal Knights","portal","Super Portal","The  PORTAL  2"]')
assert.equal(JSON.stringify(h.searchRank(games, 'portal 2').map(g => g.title)), '["The  PORTAL  2"]')
assert.equal(h.searchRank(games, '  ').length, 0)
assert.equal(h.searchRank(games, 'zzz').length, 0)
assert.equal(h.searchRank(games, 'a', 2).length, 2)

const merged = h.mergeUiPrefs({
  version: 1, page: 'wishlist',
  lists: { deals: { sort: 'price', minDiscount: 75, shop: 'GOG', query: 'not saved' }, storesales: { sort: 'name', minDiscount: 50 }, wishlist: { sort: 'name', onSaleOnly: true } },
})
assert.equal(merged.page, 'wishlist')
assert.equal(merged.lists.deals.sort, 'price')
assert.equal(merged.lists.deals.minDiscount, 75)
assert.equal(merged.lists.deals.shop, 'GOG')
assert.equal(h.mergeUiPrefs(null).lists.deals.shop, '')
for (const shop of ['', 'x'.repeat(65), 42, null]) assert.equal(h.mergeUiPrefs({ version: 1, lists: { deals: { shop } } }).lists.deals.shop, '')
assert.equal(h.mergeUiPrefs({ version: 1, lists: { deals: { shop: 'x'.repeat(64) } } }).lists.deals.shop, 'x'.repeat(64))
assert.equal('shop' in merged.lists.storesales, false)
assert.equal(merged.lists.wishlist.onSaleOnly, true)
assert.equal('query' in merged.lists.deals, false)
assert.equal(h.mergeUiPrefs({ version: 2, page: 'settings' }).page, 'free')

assert.equal(JSON.stringify(h.state.claimed), '[]') // no localStorage in node: falls back to nothing claimed
assert.equal(JSON.stringify(h.parseClaimed(['a', 2, 'b'])), '["a","b"]')
assert.equal(JSON.stringify(h.parseClaimed({ a: 1 })), '[]')
assert.equal(JSON.stringify(h.parseClaimed('a')), '[]')
assert.equal(JSON.stringify(h.parseClaimed(null)), '[]')
assert.equal(JSON.stringify(h.toggleClaimed(['a'], 'b')), '["a","b"]')
assert.equal(JSON.stringify(h.toggleClaimed(['a', 'b'], 'a')), '["b"]')
// claims are keyed by type + normalised title, so a game keeps its claim when the surviving source id changes
const freeGame = (id, title, type = 'free') => ({ id, title, type })
assert.equal(h.claimKey(freeGame('epic-1', 'Hades!')), h.claimKey(freeGame('gp-9', 'hades')))
assert.equal(h.claimKey(freeGame('epic-1', 'Hades!')), 'free:hades')
// combining vowel signs are Unicode Alphabetic (like the backend's is_alphanumeric), so distinct titles stay distinct
assert.notEqual(h.claimKey(freeGame('a', 'कल')), h.claimKey(freeGame('b', 'काल')))
assert.equal(h.claimKey(freeGame('x', '★★★')), 'free:★★★') // no alphabetic/numeric chars: whitespace-tidy fallback
assert.equal(h.claimKey({ id: 'w1', title: 'Weekend Game', type: 'weekend' }), 'weekend:weekendgame')
assert.equal(JSON.stringify(h.pruneClaimed(['gone'], [freeGame('a', 'A'), freeGame('b', 'B')])), '[]')
const partialGames = [freeGame('gp-1', 'B')]
assert.deepEqual([...h.pruneClaimed(['free:hades'], partialGames, ['Epic free games: timeout'])], ['free:hades'],
  'a partial first poll must not forget a claim from a missing store')
assert.deepEqual([...h.pruneClaimed(['free:hades'], partialGames, ['Epic sales: timeout'])], [],
  'a failed sales feed does not prevent pruning giveaways')
// an old claim stored as a raw source id migrates to the key of the game that id belongs to
assert.equal(JSON.stringify(h.pruneClaimed(['epic-1', 'gp-9', 'gone'], [freeGame('epic-1', 'Hades'), freeGame('gp-9', 'Hades!')])), '["free:hades"]')
// the migration must be applied even when the array length is unchanged (one legacy claim -> one key)
assert.equal(h.claimsChanged(['epic-1'], ['free:hades']), true)
assert.equal(h.claimsChanged(['free:hades'], ['free:hades']), false)
assert.equal(h.claimsChanged(['a', 'b'], ['a']), true)
assert.equal(h.claimsChanged(['a'], ['a', 'b']), true)
assert.equal(JSON.stringify(h.claimedLast([freeGame('a', 'A'), freeGame('b', 'B'), freeGame('c', 'C'), freeGame('d', 'D')], ['free:a', 'free:c']).map(g => g.id)), '["b","d","a","c"]')

assert.equal(JSON.stringify(h.state.seen), '{"deals":null,"storesales":null,"wishlist":null}') // no localStorage: first run, nothing tagged
assert.equal(JSON.stringify(h.parseSeen({ deals: ['a', 2], storesales: 'x' })), '{"deals":["a"],"storesales":null,"wishlist":null}')
assert.equal(JSON.stringify(h.parseSeen('deals')), '{"deals":null,"storesales":null,"wishlist":null}')
assert.equal(h.newIds(['a', 'b'], null).size, 0)
assert.equal(JSON.stringify([...h.newIds(['a', 'b', 'c'], ['b'])]), '["a","c"]')
assert.equal(JSON.stringify(h.mergeSeen({ deals: ['old'], storesales: null }, 'deals', ['a', 'b', 'a'])), '{"deals":["a","b"],"storesales":null}')
const seenBefore = { deals: ['a'], storesales: ['s'] }
assert.equal(h.mergeSeen(seenBefore, 'storesales', []), seenBefore) // empty list may be a failed load: keep the old set
// Store sales: leaving after the Steam tab marks only what it showed; unopened GOG keeps its old seen ids, its new sale stays new
assert.equal(h.state.salesViewed.size, 0)
const salesNow = { steam: [{ id: 's1' }, { id: 's2' }], gog: [{ id: 'g1' }, { id: 'g2' }], epic: [] }
const salesSeen = h.salesSeenIds(salesNow, new Set(['s1', 's2']), ['s1', 'g1', 'gone'])
assert.equal(JSON.stringify(salesSeen), '["s1","s2","g1"]')
assert.equal(JSON.stringify([...h.newIds(Object.values(salesNow).flat().map(d => d.id), salesSeen)]), '["g2"]')
assert.equal(JSON.stringify(h.salesSeenIds(salesNow, new Set(['s1', 's2', 'g1', 'g2']), [])), '["s1","s2","g1","g2"]')
// a Steam sale that arrived after the Steam tab was left (only GOG re-rendered) stays new
assert.equal(JSON.stringify(h.salesSeenIds({ ...salesNow, steam: [...salesNow.steam, { id: 's9' }] }, new Set(['s1', 's2', 'g1', 'g2']), [])), '["s1","s2","g1","g2"]')
const dealsNow = [{ id: 'a', title: 'A' }, { id: 'b', title: 'B' }, { id: 'c', title: 'C' }, { id: 'd', title: 'D' }]
assert.equal(JSON.stringify(h.dealsSeenIds(dealsNow, ['b'], ['a', 'b', 'c', 'd'])), '["a","b","c","d"]') // search one, leave: others stay seen
assert.equal(JSON.stringify([...h.newIds(dealsNow.map(d => d.id), h.dealsSeenIds(dealsNow, ['b'], ['a', 'b', 'c', 'd']))]), '[]')
h.state.settings.hidden = ['a']
assert.equal(JSON.stringify(h.dealsSeenIds(dealsNow, ['b'], ['a', 'b', 'c', 'd'])), '["a","b","c","d"]') // hidden A stays seen
assert.equal(JSON.stringify(h.dealsSeenIds(dealsNow, ['a', 'b'], ['b'])), '["a","b"]') // viewed then hidden stays seen
h.state.settings.hidden = []

// Wishlist: only discounted games count, a new sale after full price is a new key, hidden titles never light the dot
const wish = (id, discount, name = id) => ({ store: 'gog', id, name, priceInfo: discount == null ? null : { discount } })
assert.equal(h.wishlistKey(wish('7', 30)), 'gog:7:30')
h.state.wishlist = [wish('a', 30), wish('b', 0), wish('c', null), wish('d', 50, 'Hidden Game')]
h.state.settings.hidden = ['hidden game']
assert.equal(JSON.stringify(h.seenIds('wishlist')), '["gog:a:30","gog:d:50"]')
assert.equal(JSON.stringify(h.seenIds('wishlist', true)), '["gog:a:30"]')
assert.equal(JSON.stringify(h.mergeSeen({ wishlist: null }, 'wishlist', [], true)), '{"wishlist":[]}') // loaded, nothing on sale: seed empty
assert.equal(JSON.stringify([...h.newIds([h.wishlistKey(wish('a', 30))], ['gog:a:20'])]), '["gog:a:30"]')
// Wishlist seen ids work like the store-sales ones: only rows the current tab rendered (plus what was
// seen before) are recorded, so a store tab that was never open keeps its New tags
const wrow = (store, id, discount) => ({ store, id, name: id, priceInfo: discount == null ? null : { discount } })
const wlNow = [wrow('steam', 's1', 30), wrow('gog', 'g1', 50), wrow('steam', 's2', 0), wrow('gog', 'g2', null)]
assert.equal(JSON.stringify(h.wishlistSeenIds(wlNow, new Set(['steam:s1:30']), ['gog:g1:50', 'gone:x:10'])), '["steam:s1:30","gog:g1:50"]')
assert.equal(JSON.stringify(h.wishlistSeenIds(wlNow, new Set(['steam:s1:30']), [])), '["steam:s1:30"]') // the GOG tab was never shown
// After a restart there are no cached GOG rows. Viewing Steam during a GOG outage
// must not make every old GOG discount look new once the store answers again.
const partialSales = h.salesSeenIds({ steam: [{ id: 'steam-1' }], gog: [] }, new Set(['steam-1']), ['gog-7', 'steam-2'], ['GOG sales: HTTP 503'])
const partialWishlist = h.wishlistSeenIds([wrow('steam', '1', 30)], new Set(['steam:1:30']), ['gog:7:50', 'steam:2:30'], { gog: 'HTTP 503' })
assert.deepEqual([[...partialSales], [...partialWishlist]], [['steam-1', 'gog-7'], ['steam:1:30', 'gog:7:50']])
assert.deepEqual([...h.newIds(['gog:7:50', 'gog:8:40'], partialWishlist)], ['gog:8:40'])
h.state.wishlist = []; h.state.settings.hidden = []

const items = [
  { title: 'Beta B', price: 8, cut: 50, shop: 'Steam' }, { title: 'Alpha', price: 5, cut: 90, shop: 'GOG' },
  { title: 'Beta A', price: 3, cut: 10, shop: 'Steam' }, { title: 'Gamma', price: 2, cut: 0, shop: 'Fanatical' },
]
const filters = h.state.listFilters.deals
filters.query = 'BETA'; filters.sort = 'name'
assert.equal(JSON.stringify(h.filteredSorted(items, 'deals').map(x => x.title)), '["Beta A","Beta B"]')
filters.query = ''; filters.sort = 'price'
assert.equal(JSON.stringify(h.filteredSorted(items, 'deals').map(x => x.title)), '["Gamma","Beta A","Alpha","Beta B"]')
filters.sort = 'discount'; filters.minDiscount = 75
assert.equal(JSON.stringify(h.filteredSorted(items, 'deals').map(x => x.title)), '["Alpha"]')
filters.minDiscount = 0; filters.onSaleOnly = true
assert.equal(JSON.stringify(h.filteredSorted(items, 'deals').map(x => x.title)), '["Alpha","Beta B","Beta A"]')
filters.onSaleOnly = false; filters.shop = 'Steam'
assert.equal(JSON.stringify(h.filteredSorted(items, 'deals').map(x => x.title)), '["Beta B","Beta A"]')
filters.query = 'alpha'
assert.equal(h.filteredSorted(items, 'deals').length, 0)
filters.query = ''; filters.shop = ''
assert.equal(h.filteredSorted(items, 'deals').length, 4)
h.state.settings.hidden = ['beta b']
assert.equal(JSON.stringify(h.filteredSorted(items, 'deals').map(x => x.title)), '["Alpha","Beta A","Gamma"]')
assert.equal(h.filteredSorted([{ name: 'Beta B', priceInfo: { discount: 80 } }], 'wishlist', { title: item => item.name, price: item => item.priceInfo.final, discount: item => item.priceInfo.discount }).length, 1)
h.state.settings.hidden = []
filters.sort = 'rating' // rating desc, unrated last, ties by discount
assert.equal(JSON.stringify(h.filteredSorted([{ title: 'U', cut: 99 }, { title: 'A', rating: 80, cut: 10 }, { title: 'B', rating: 95, cut: 5 }, { title: 'C', rating: 80, cut: 60 }], 'deals').map(x => x.title)), '["B","C","A","U"]')
filters.sort = 'discount'
assert.equal(h.mergeUiPrefs({ version: 1, lists: { deals: { sort: 'rating' }, wishlist: { sort: 'rating' } } }).lists.deals.sort, 'rating')
assert.equal(h.mergeUiPrefs({ version: 1, lists: { wishlist: { sort: 'rating' } } }).lists.wishlist.sort, 'discount')
assert.equal(JSON.stringify(h.dealShops([...items, { title: 'No shop' }])), '[["Fanatical",1],["GOG",1],["Steam",2]]')

// Paged lists: first `shown` items, the rest counted (never negative)
const many = Array.from({ length: 250 }, (_, i) => i)
assert.equal(h.PAGE_SIZE, 100)
assert.equal(JSON.stringify([h.pageSlice(many, 100).page.length, h.pageSlice(many, 100).left]), '[100,150]')
assert.equal(h.pageSlice(many, 200).page[199], 199)
assert.equal(JSON.stringify([h.pageSlice(many, 300).page.length, h.pageSlice(many, 300).left]), '[250,0]')
assert.equal(h.pageSlice([], 100).left, 0)

context.now = new Date('2026-10-18T12:00:00Z')
assert.equal(vm.runInContext(nextSale, context).name, 'Winter Sale') // Steam Scream is a fest, not listed in SALES
// a sale opens and closes at 10:00 Pacific on its first and last day: 18:00 UTC in winter, 17:00 UTC in summer
assert.equal(h.saleState(h.SALES[3], new Date('2026-12-17T17:59:00Z')), 'upcoming')
assert.equal(h.saleState(h.SALES[3], new Date('2026-12-17T18:00:00Z')), 'live')
const winterEnds = 1799085600_000 // when Steam's own Winter Sale 2026 discounts run out (discount_expiration)
assert.equal(h.saleState(h.SALES[3], new Date(winterEnds - 1)), 'live')
assert.equal(h.saleState(h.SALES[3], new Date(winterEnds)), 'past')
assert.equal(h.saleState(h.SALES[1], new Date('2026-06-25T17:00:00Z')), 'live')
assert.equal(h.saleState(h.SALES[1], new Date('2026-07-09T17:00:00Z')), 'past')
// the month rule behind it would be an hour off in early March and early November: no date in the calendar may be there
const pacificHour = new Intl.DateTimeFormat('en-US', { timeZone: 'America/Los_Angeles', hour: 'numeric', hourCycle: 'h23' })
for (const day of h.SALES.flatMap(s => [s.start, s.end])) assert.equal(pacificHour.format(h.saleMoment(day)), '10', day)
// an estimated sale is only a guess: the calendar page doesn't call it live, just like the notice
context.now = new Date('2026-12-24T12:00:00Z')
for (const est of [false, true]) {
  context.s = { ...h.SALES[3], est }
  assert.equal(vm.runInContext(liveLabel, context), !est)
}
h.state.lastChecked = Date.now() - 7 * 60_000
h.updateRefreshAge()
assert.equal(label.textContent, 'Updated 7 min ago')
h.state.lastChecked = Date.now()
h.updateRefreshAge()
assert.equal(label.textContent, 'Updated just now')

// Sale-theme lifecycle: each step feeds the last result back in, like settings saved across polls/restarts
let look = { theme: 'lavender', baseTheme: 'lavender', lastSaleTheme: '' }
const step = (key, pick, keep) => { if (pick) Object.assign(look, pick); look = { ...look, ...h.nextTheme(look, key, keep) }; return `${look.theme}/${look.lastSaleTheme}` }
assert.equal(step(''), 'lavender/')                                            // no sale
assert.equal(step(null), 'lavender/')                                          // detection failed: no change
assert.equal(step('winter'), 'winter/winter')                                  // sale starts: switch once
assert.equal(step('winter'), 'winter/winter')
assert.equal(step('winter', { theme: 'forest', baseTheme: 'forest' }), 'forest/winter') // user picks a base theme mid-sale
assert.equal(step('winter'), 'forest/winter')                                  // ...and it sticks across a restart
assert.equal(step(null), 'forest/winter')                                      // a failed check at startup doesn't reset it
assert.equal(step('winter'), 'forest/winter')
assert.equal(step('winter', { theme: 'winter' }), 'winter/winter')             // picks the sale theme again
assert.equal(step('steam-sale'), 'winter/winter')                              // banner rotated out, sale still on: theme stays
assert.equal(step('winter'), 'winter/winter')                                  // banner back: same sale, no flip
assert.equal(step(''), 'forest/')                                              // sale ends: back to baseTheme
assert.equal(step('summer'), 'summer/summer')                                  // next different sale switches again
assert.equal(step('autumn'), 'autumn/autumn')                                  // a sale straight after another switches too
assert.equal(step('', { theme: 'summer' }), 'forest/')                         // ends while on another sale's theme: baseTheme
assert.equal(step('seasonal'), 'forest/')                                      // unknown sale with no theme: no change
assert.equal(step('lunar', null, true), 'forest/lunar')                        // tour theme pick wins, but the sale is recorded
assert.equal(step('lunar'), 'forest/lunar')
assert.equal(step('', { theme: 'lunar', baseTheme: 'gone' }), 'midnight/')     // unknown baseTheme falls back to midnight

// price targets: cents, $0.01–$10,000; compared with the cheaper offer, USD only
assert.equal(h.parseTarget('12.345'), 12.35)
assert.equal(h.parseTarget('10000'), 10000)
for (const bad of ['', '0', '0.004', '-1', '10000.01', 'abc', 'Infinity']) assert.equal(h.parseTarget(bad), null, bad)

h.state.proton = { 440: 'gold', 7: '<img src=x>', 8: 'constructor' }
assert.equal(h.protonTier('440'), 'gold')
assert.equal(h.protonText('440'), 'ProtonDB: Gold')
assert.match(h.protonTag('440'), /class="proton-tag gold".*🐧 Gold.*ProtonDB: Gold\./)
for (const id of [null, undefined, '9', '7', '8', 'constructor']) assert.equal(h.protonTag(id), '', String(id)) // unknown or unexpected tiers never render
// a game listed without an appid (Epic, GOG) gets its title match's tier; its own appid always wins
h.state.steamIds = { 'Hades™': '440', Odd: '7' }
assert.equal(h.protonTier(null, 'Hades™'), 'gold')
assert.equal(h.protonText(undefined, 'Hades™'), 'ProtonDB: Gold')
assert.match(h.protonTag(null, 'Hades™'), /class="proton-tag gold".*🐧 Gold/)
assert.equal(h.protonTier('9', 'Hades™'), null)
for (const title of ['Odd', 'Hades', 'constructor', '__proto__', 'toString', undefined]) assert.equal(h.protonTag(null, title), '', String(title))
h.state.steamIds = {}
h.state.proton = {}
const targeted = { store: 'gog', id: 'g1', priceInfo: { final: 15, currency: 'USD' }, cheapest: { price: 9.5 } }
assert.equal(h.targetKey(targeted), 'gog:g1')
assert.equal(h.targetPrice(targeted), 9.5)
assert.equal(h.targetHit(targeted, 9.5), true)
assert.equal(h.targetHit(targeted, 9.49), false)
assert.equal(h.targetHit({ ...targeted, priceInfo: { final: 5, currency: 'EUR' } }, 10), false)
assert.equal(h.targetHit(targeted, undefined), false)

assert.equal(h.nextIndex(-1, 5, 1), 0)    // J with nothing focused: first item
assert.equal(h.nextIndex(-1, 5, -1), 4)   // K with nothing focused: last item
assert.equal(h.nextIndex(2, 5, 1), 3)
assert.equal(h.nextIndex(2, 5, -1), 1)
assert.equal(h.nextIndex(4, 5, 1), 4)     // stops at the ends
assert.equal(h.nextIndex(0, 5, -1), 0)
assert.equal(h.nextIndex(-1, 0, 1), -1)   // empty list

// Money and dates as they are shown on a card
assert.equal(h.fmt$(0), 'Free')
assert.equal(h.fmt$(4.999), '$5.00')
assert.equal(h.fmt$('n/a'), 'Free')
assert.equal(h.salePriceDescription(19.99, 4.99, 75, ''), 'Was $19.99, now $4.99, 75% off')
assert.equal(h.salePriceDescription(19.99, 4.99, 75, '$4.99'), 'Was $19.99, now $4.99, 75% off')
assert.equal(h.salePriceDescription(19.99, 4.99, 75, '4.99 EUR', 'EUR'), 'Was 19.99 EUR, now 4.99 EUR, 75% off') // GOG can price in the account's currency
assert.equal(h.fmt$(19.99, 'EUR'), '19.99 EUR')
assert.equal(h.fmt$(19.99, 'USD'), '$19.99')
assert.equal(h.fmt$(0, 'EUR'), 'Free')
assert.equal(h.salePriceDescription(0, 0, 100, ''), 'Was Free, now Free, 100% off')

// How long a giveaway still has: days, then hours, then "soon"
const later = ms => new Date(Date.now() + ms).toISOString()
assert.equal(h.timeLeft(''), '')
assert.equal(h.timeLeft(later(-1000)), 'ended')
assert.equal(h.timeLeft(later(2.5 * 86400000)), '2d left')
assert.equal(h.timeLeft(later(3.5 * 3600000)), '3h left')
assert.equal(h.timeLeft(later(30 * 60000)), 'ending soon')
assert.equal(h.endDateLabel(later(-1000)), 'Ended')
assert.equal(h.endDateLabel(later(30 * 60000)), 'Ends soon')
assert.equal(h.endDateLabel(later(2.5 * 86400000)), 'Ends in 2d')
assert.equal(h.endDateLabel(later(3.5 * 3600000)), 'Ends in 3h')

// The soonest end date first; a row without one goes last
const dated = [{ id: 'a', endDate: '2026-10-20T00:00:00Z' }, { id: 'b', endDate: '' }, { id: 'c', endDate: '2026-10-22T00:00:00Z' }, { id: 'd', endDate: 'nope' }]
assert.equal(JSON.stringify(h.endsFirst(dated).map(x => x.id)), '["a","c","b","d"]')
assert.equal(JSON.stringify(dated.map(x => x.id)), '["a","b","c","d"]') // the list is not sorted in place

// An upcoming giveaway: the date is only in the label, so the format is the browser's
assert.equal(h.startDateLabel(''), 'Free soon')
assert.equal(h.startDateLabel('nope'), 'Free soon')
assert.equal(h.startDateLabel('2020-01-01T00:00:00Z'), 'Free now')
assert.equal(h.startDateLabel('2030-01-01T00:00:00Z').startsWith('Free from '), true)

assert.equal(h.fmtChecked(0), '')
// The sales calendar prints the listed day in every timezone (UTC midnight is the day before west of Greenwich)
const tz = process.env.TZ
for (const [zone, days] of [['America/Los_Angeles', 1], ['Pacific/Auckland', 1], ['UTC', 0]]) {
  process.env.TZ = zone
  // the countdown says "Today" on the user's own day, so not yet at 5 pm in Los Angeles the evening before
  assert.equal(h.daysToSale(h.SALES[3], new Date('2026-12-17T01:00:00Z')), days, zone)
  assert.equal(h.daysToSale(h.SALES[3], new Date('2026-12-17T17:59:00Z')), 0, zone)
  assert.equal(h.saleDateLabel(new Date('2026-12-17'), new Date('2026-10-18T12:00:00Z')), 'Dec 17', zone)
  assert.equal(h.saleDateLabel(new Date('2027-01-04'), new Date('2026-10-18T12:00:00Z')), 'Jan 4, 2027', zone)
  // the year compares with now's UTC year, not the local one (Auckland is already in 2027 while UTC is still 2026)
  assert.equal(h.saleDateLabel(new Date('2027-01-01'), new Date('2026-12-31T23:30:00Z')), 'Jan 1, 2027', zone)
}
if (tz === undefined) delete process.env.TZ; else process.env.TZ = tz
assert.equal(h.fmtChecked(Date.now()), 'updated just now')
assert.match(h.fmtChecked(Date.now() - 30000), /^updated 3[01]s ago$/) // the clock may tick between the two reads
assert.equal(h.fmtChecked(Date.now() - 5 * 60000), 'updated 5m ago')
assert.equal(h.fmtChecked(Date.now() - 3 * 3600000), 'updated 3h ago')

// Edge cases: values the backend should never send must not read as a price, a time or a match
assert.equal(h.timeLeft('not a date'), '') // an unparseable end date is not "ending soon"
assert.equal(h.endDateLabel('not a date'), '')
assert.equal(h.endDateLabel(''), '')
assert.equal(h.timeLeft(later(86400000 - 1000)), '23h left')
assert.equal(h.timeLeft(later(86400000 + 1000)), '1d left')
assert.equal(h.timeLeft(later(3600000 - 1000)), 'ending soon')
assert.equal(h.fmt$(null), 'Free')
assert.equal(h.fmt$(undefined), 'Free')
assert.equal(h.fmt$(NaN), 'Free')
assert.equal(h.fmt$('4.5'), '$4.50')
assert.equal(h.fmt$(0.01), '$0.01')
assert.equal(h.fmt$(1234.5), '$1234.50')
assert.equal(h.fmt$(10000), '$10000.00')
assert.equal(h.fmt$(-0), 'Free')
const nullFinal = { store: 'steam', id: '1', priceInfo: { final: null, currency: 'USD' }, cheapest: null }
assert.equal(h.targetPrice(nullFinal), null) // NaN serialized as null used to become Math.min(null, …) = 0
assert.equal(h.targetHit(nullFinal, 10), false)
assert.equal(h.targetPrice({ priceInfo: { final: 5, currency: 'USD' }, cheapest: { price: null } }), 5)
assert.equal(h.targetPrice({ priceInfo: null }), null)
assert.equal(h.targetHit({ priceInfo: { final: 10.005, currency: 'USD' } }, 10), true)
assert.equal(h.targetHit({ priceInfo: { final: 10.006, currency: 'USD' } }, 10), false)
assert.equal(h.parseTarget('0.005'), 0.01)
assert.equal(h.parseTarget(' 5 '), 5)
for (const bad of [null, undefined, NaN, '1e999', '-0']) assert.equal(h.parseTarget(bad), null, String(bad))
assert.equal(h.pageSlice(many, 0).left, 250)
assert.equal(h.pageSlice(many, 250).left, 0)
assert.equal(h.pageSlice(many, 249).left, 1)
assert.equal(h.pageSlice(many, Infinity).page.length, 250)
// unicode in search: lowercasing is per code point, runs of any whitespace collapse, accents are not folded
const uni = ['Ünïcode Quest', 'ÜNÏCODE', '日本語 ゲーム', 'Straße', 'עברית game', '🎮  Emoji   Game', 'café'].map(title => ({ title }))
assert.equal(JSON.stringify(h.searchRank(uni, 'ünï').map(g => g.title)), '["Ünïcode Quest","ÜNÏCODE"]')
assert.equal(JSON.stringify(h.searchRank(uni, '日本語  ゲーム').map(g => g.title)), '["日本語 ゲーム"]')
assert.equal(JSON.stringify(h.searchRank(uni, 'STRASSE').map(g => g.title)), '[]') // no ß folding
assert.equal(JSON.stringify(h.searchRank(uni, '🎮 emoji').map(g => g.title)), '["🎮  Emoji   Game"]')
assert.equal(JSON.stringify(h.searchRank(uni, 'עברית').map(g => g.title)), '["עברית game"]')
assert.equal(h.searchRank(uni, 'cafe').length, 0)
assert.equal(h.searchRank([{ title: null }, {}, { title: 5 }], '5').length, 1)
assert.equal(h.searchRank(uni, 'e', 0).length, 0)
// the whole title is one match, even when another row holds it twice
assert.equal(h.searchRank([{ title: 'aa' }, { title: 'aa' }], 'a').length, 2)
// seen bookkeeping: duplicates collapse, an empty list that did load clears the set, ids compare as exact strings
assert.equal(JSON.stringify(h.mergeSeen({ deals: ['x'] }, 'deals', [], true)), '{"deals":[]}')
assert.equal(JSON.stringify([...h.newIds(['10', '1'], ['1'])]), '["10"]')
assert.equal(JSON.stringify([...h.newIds(['a', 'a'], [])]), '["a"]')
assert.equal(JSON.stringify(h.parseSeen({ deals: [] })), '{"deals":[],"storesales":null,"wishlist":null}')
assert.equal(JSON.stringify(h.parseSeen([1])), '{"deals":null,"storesales":null,"wishlist":null}')
assert.equal(JSON.stringify(h.parseSeen(undefined)), '{"deals":null,"storesales":null,"wishlist":null}')
assert.equal(JSON.stringify(h.parseSeen(null)), '{"deals":null,"storesales":null,"wishlist":null}')
// refresh age: a clock set back (future timestamp) is "just now"; hours read as minutes
h.state.lastChecked = Date.now() + 3600000
h.updateRefreshAge()
assert.equal(label.textContent, 'Updated just now')
h.state.lastChecked = Date.now() - 125 * 60_000
h.updateRefreshAge()
assert.equal(label.textContent, 'Updated 125 min ago')
for (const bad of [0, -5, NaN, 'x', null]) { h.state.lastChecked = bad; h.updateRefreshAge(); assert.equal(label.textContent, 'Never', String(bad)) }
assert.equal(h.fmtChecked(Date.now() + 5000), 'updated just now')
assert.equal(h.fmtChecked(Date.now() - 59 * 60000), 'updated 59m ago')
assert.equal(h.fmtChecked(Date.now() - 3600000), 'updated 1h ago')
// sale price text keeps the store's own formatted price and survives odd inputs
assert.equal(h.salePriceDescription(1234.5, 0.99, 99, ''), 'Was $1234.50, now $0.99, 99% off')
assert.equal(h.salePriceDescription(NaN, NaN, 0, null), 'Was Free, now Free, 0% off')
// J/K from a stale position beyond the list still lands on the last row
assert.equal(h.nextIndex(9, 3, 1), 2)
assert.equal(h.nextIndex(9, 3, -1), 2)

assert.equal(h.gameStoreName('steam'), 'Steam')
assert.equal(h.gameStoreName('gog'), 'GOG')
assert.equal(h.gameStoreName('epic'), 'Epic Games')
assert.equal(h.gameStoreName('other'), 'other')
assert.equal(h.gameStoreName(), 'Store')
// the app button only appears when the card URL is on the store's own domain
assert.equal(h.urlOnStoreDomain('steam', 'https://store.steampowered.com/app/620/?utm=1'), true)
assert.equal(h.urlOnStoreDomain('Steam', 'https://steamcommunity.com/id/x'), true)
assert.equal(h.urlOnStoreDomain('gog', 'https://www.gog.com/en/game/the_witcher_3'), true)
assert.equal(h.urlOnStoreDomain('epic', 'https://store.epicgames.com/en-US/p/slug'), true)
assert.equal(h.urlOnStoreDomain('steam', 'https://www.gamerpower.com/giveaway/123'), false)
assert.equal(h.urlOnStoreDomain('gamerpower', 'https://www.gamerpower.com/giveaway/123'), false)
assert.equal(h.urlOnStoreDomain('steam', 'https://steampowered.com.evil.example/app/60'), false)
assert.equal(h.urlOnStoreDomain('steam', 'https://notsteampowered.com/app/60'), false)
assert.equal(h.urlOnStoreDomain('steam', 'not a url'), false)
assert.equal(h.urlOnStoreDomain('steam', ''), false)
assert.equal(h.urlOnStoreDomain('steam', undefined), false)
// how a card opens in its store's launcher: store-domain URLs deep-link directly, off-domain ones
// (a GamerPower card links to gamerpower.com even for an Epic giveaway) go via the title/app-id lookup
assert.equal(JSON.stringify(h.cardLauncherOpen('epic', 'https://store.epicgames.com/en-US/p/wondering-heart', null, 'Wondering Heart')),
  JSON.stringify({ key: 'epic', cmd: 'openInApp', args: ['epic', 'https://store.epicgames.com/en-US/p/wondering-heart', null] }))
assert.equal(JSON.stringify(h.cardLauncherOpen('epic', 'https://www.gamerpower.com/open/wondering-heart-epic-games-giveaway', null, 'Wondering Heart')),
  JSON.stringify({ key: 'epic', cmd: 'openDealInApp', args: ['epic', 'Wondering Heart', 'https://www.gamerpower.com/open/wondering-heart-epic-games-giveaway'] }))
assert.equal(JSON.stringify(h.cardLauncherOpen('Epic Games', 'https://www.gamerpower.com/open/x', null, 'X')),
  JSON.stringify({ key: 'epic', cmd: 'openDealInApp', args: ['epic', 'X', 'https://www.gamerpower.com/open/x'] }))
assert.equal(JSON.stringify(h.cardLauncherOpen('gog', 'https://www.gamerpower.com/open/x', null, 'X')),
  JSON.stringify({ key: 'gog', cmd: 'openDealInApp', args: ['gog', 'X', 'https://www.gamerpower.com/open/x'] }))
assert.equal(JSON.stringify(h.cardLauncherOpen('steam', 'https://www.gamerpower.com/open/hades', '1145360', 'Hades')),
  JSON.stringify({ key: 'steam', cmd: 'openSteam', args: ['1145360'] }))
assert.equal(h.cardLauncherOpen('steam', 'https://www.gamerpower.com/open/x', null, 'X'), null)
// an opaque deal id is not a Steam app id: no Steam button for it
assert.equal(h.cardLauncherOpen('steam', 'https://www.cheapshark.com/redirect?dealID=AbC', 'AbC', 'Hades'), null)
assert.equal(h.cardLauncherOpen('other', 'https://www.gamerpower.com/open/ttpk', null, 'TTPK (Stove)'), null)
assert.equal(h.cardLauncherOpen('epic', 'not a url', null, 'X')?.cmd, 'openDealInApp')
// a loot/DLC giveaway's cleaned title is the base game's: no launcher button off-domain, only Browser
assert.equal(h.cardLauncherOpen('epic', 'https://www.gamerpower.com/open/foo-dlc', null, 'Foo', 'loot'), null)
assert.equal(h.cardLauncherOpen('steam', 'https://www.gamerpower.com/open/foo-dlc', '1145360', 'Foo', 'loot'), null)
assert.equal(JSON.stringify(h.cardLauncherOpen('epic', 'https://www.gamerpower.com/open/foo', null, 'Foo', 'free')),
  JSON.stringify({ key: 'epic', cmd: 'openDealInApp', args: ['epic', 'Foo', 'https://www.gamerpower.com/open/foo'] }))
assert.equal(h.srcIcon('steam'), '🎮')
assert.equal(h.srcIcon('epic'), '🕹️')
assert.equal(h.srcIcon('gog'), '⚔️')
assert.equal(h.srcIcon('other'), '🎮')

// A poll with the same data but a later check time is "unchanged"; any data difference is not
assert.equal(h.dataSig({ deals: [1], lastChecked: 1 }), h.dataSig({ deals: [1], lastChecked: 2 }))
assert.notEqual(h.dataSig({ deals: [1], lastChecked: 1 }), h.dataSig({ deals: [2], lastChecked: 1 }))

// Escaping: every remote string that goes near innerHTML; `'` passes through because every
// attribute interpolation in app.js is double-quoted (the tripwire below fails if one ever isn't)
assert.equal(h.escHtml(`<tag a="&">'`), '&lt;tag a=&quot;&amp;&quot;&gt;\'')
assert.equal(h.escHtml(`<b>&"'</b>`), '&lt;b&gt;&amp;&quot;\'&lt;/b&gt;')
assert.equal(h.escHtml('Hades & Co'), 'Hades &amp; Co')
assert.equal(h.escHtml(''), '')
assert.equal(h.escHtml(null), '')
assert.equal(h.escHtml(5), '5')
assert.equal(/='\$\{[^}]*escHtml\(/.test(app), false) // no single-quoted attribute carries an escaped value

// ProtonDB: all five tiers render (capitalised, on the 🐧 tag); anything else never does
h.state.proton = { 1: 'platinum', 2: 'gold', 3: 'silver', 4: 'bronze', 5: 'borked', 6: 'pending', 7: 'Platinum' }
for (const [id, tier] of Object.entries(h.state.proton).slice(0, 5)) {
  assert.match(h.protonTag(id), new RegExp(`class="proton-tag ${tier}".*🐧 ${tier[0].toUpperCase() + tier.slice(1)}`), tier)
  assert.equal(h.protonText(id), `ProtonDB: ${tier[0].toUpperCase() + tier.slice(1)}`)
}
for (const id of [6, 7]) assert.equal(h.protonTag(String(id)), '', `tier ${h.state.proton[id]} must not render`) // pending and wrong-case are unknown
h.state.proton = {}

// "Lowest ever": USD store prices at their all-time low, with a cent of slack
const low = (final, lowest, currency = 'USD', discount = 50) => h.wishlistLowestTag({ lowest, priceInfo: { final, lowest, currency, discount } })
assert.match(low(4.99, 4.99), /Lowest ever/)
assert.match(low(4.995, 4.99), /Lowest ever/)  // a cent above the low still counts
assert.equal(low(5.00, 4.99), '')              // more than that: no tag
assert.equal(low(4.99, 4.99, 'EUR'), '')       // CheapShark's low is USD: only USD compares
assert.equal(low(4.99, 4.99, 'USD', 0), '')    // not on sale: the tag is only for sales
assert.equal(low(4.99, null), '')

// Calendar: the sale name carries its theme key
assert.equal(h.saleKey({ name: 'Steam Winter Sale' }), 'winter')
assert.equal(h.saleKey({ name: 'Lunar New Year Sale' }), 'lunar')
assert.equal(h.saleKey({ name: 'Autumn Sale' }), 'autumn')
assert.equal(h.saleKey({ name: 'Weekly Deals' }), undefined)
assert.equal(h.saleKey({ name: 'Steam Scream Fest' }), undefined) // a fest, not a seasonal sale

// A failed update check keeps the offer already shown; only a reached answer replaces it
const offered = { version: '0.10.0' }
assert.equal(h.updateAfterCheck(offered, null, false), offered)
assert.equal(h.updateAfterCheck(null, null, false), null)
assert.equal(h.updateAfterCheck(offered, null, true), null) // reached, and nothing newer: the offer is gone
assert.equal(h.offeredUpdate(offered), offered)
assert.equal(h.offeredUpdate({ version: '1.0.0', viaRepo: true }), null) // a repo install: no button
assert.equal(h.offeredUpdate(null), null)
assert.equal(h.updateAfterCheck(null, offered, true), offered)

// An empty wishlist right after a failed check is not "Wishlist is empty"
assert.equal(h.wishlistEmptyMessage(0, null, false, 0), 'Wishlist is empty.')
assert.equal(h.wishlistEmptyMessage(0, null, false, 2), 'No games in this store wishlist.')
assert.equal(h.wishlistEmptyMessage(1, null, false, 0), 'Wishlist could not be loaded. See “Something went wrong” in the sidebar, then choose Copy error.')
assert.equal(h.wishlistEmptyMessage(0, 'Couldn\'t update: offline', false, 0), 'Wishlist could not be loaded. See “Something went wrong” in the sidebar, then choose Copy error.', 'a failed check must not read "Wishlist is empty"')
assert.equal(h.wishlistEmptyMessage(0, null, true, 0), 'Steam’s public API can’t see your wishlist (profile or wishlist not Public). Make it Public in Steam → Privacy Settings.')

// "No free games right now" is only true when the check worked; a failed check says so instead
assert.equal(h.freeSourceFailed(['Epic free games: HTTP 500']), true, 'a failed giveaway source makes the empty state say so')
assert.equal(h.freeSourceFailed(['GamerPower giveaways: timeout', 'Epic sales: x']), true)
assert.equal(h.freeSourceFailed(['Epic sales: HTTP 500', 'Steam sale detection: offline', 'GamerPower loot: x']), false, 'unrelated sources are not giveaway failures')
assert.equal(h.freeSourceFailed([]), false)
assert.equal(h.freeEmptyMessage(null, 60), 'No free games right now. We check every 1 hour.')
assert.equal(h.freeEmptyMessage(null, 15), 'No free games right now. We check every 15 minutes.')
assert.equal(h.freeEmptyMessage(null, 240), 'No free games right now. We check every 4 hours.')
assert.equal(h.freeEmptyMessage('Couldn\'t update: offline', 60), 'Free games could not be loaded. See “Something went wrong” in the sidebar, then choose Copy error.', 'a failed check must not read "No free games right now"')

// Sign-out: a failed logout keeps the account and says so (the same alert style as sign-in)
{
  const alerts = [], errs = [], navigated = []
  let gotAccounts
  const logoutAnswer = { value: null, fail: false }
  const ctx = vm.createContext({
    alert: msg => alerts.push(msg),
    setAccounts: a => { gotAccounts = a },
    updateBadges: () => {},
    renderErrors: () => errs.push(1),
    navigate: page => navigated.push(page),
    document: { querySelector: () => null }, // no target editor open
    state: { wishlist: [{ store: 'gog' }, { store: 'steam' }], page: 'wishlist', redrawPending: false },
    console,
  })
  ctx.window = { api: { logout: () => logoutAnswer.fail ? Promise.reject('config locked') : Promise.resolve(logoutAnswer.value) } }
  vm.runInContext([
    between('const STORES = ', '\nfunction storeKeyFor'),
    between('const deferRedraw', '\nfunction setAccounts'),
    between('async function signOutStore', '\n// A redraw would delete'),
    'globalThis.signOutStore = signOutStore',
  ].join('\n'), ctx)
  logoutAnswer.value = { steam: { name: 'kai' }, gog: null, epic: null }
  await ctx.signOutStore('steam')
  assert.equal(gotAccounts?.steam?.name, 'kai')
  assert.equal(JSON.stringify(ctx.state.wishlist), '[{"store":"gog"}]')
  assert.equal(alerts.length, 0)
  assert.equal(navigated.length, 1)
  logoutAnswer.fail = true
  await ctx.signOutStore('gog')
  assert.equal(alerts[0], 'GOG sign-out failed: config locked', 'a failed sign-out must say so')
  assert.equal(JSON.stringify(ctx.state.wishlist), '[{"store":"gog"}]', 'a failed sign-out keeps the wishlist rows')
  assert.equal(gotAccounts?.steam?.name, 'kai', 'a failed sign-out does not replace the accounts')
  assert.equal(navigated.length, 1, 'a failed sign-out does not navigate')
}

// Settings saves are fire-and-forget; a rejection lands in the error box instead of vanishing
{
  const errs = []
  const saveAnswer = { fail: false, value: null }
  const ctx = vm.createContext({
    state: { saveError: null },
    renderErrors: () => errs.push(1),
    console,
  })
  ctx.window = { api: { saveSettings: () => saveAnswer.fail ? Promise.reject('disk full') : Promise.resolve(saveAnswer.value) } }
  vm.runInContext(between('function persistSettings', '\nasync function loadData') + '\nglobalThis.persistSettings = persistSettings', ctx)
  saveAnswer.fail = true
  await ctx.persistSettings({ theme: 'forest' })
  assert.equal(ctx.state.saveError, 'Couldn\'t save settings: disk full', 'a rejected save must reach the error box')
  assert.equal(errs.length, 1)
  saveAnswer.fail = false
  await ctx.persistSettings({ theme: 'forest' })
  assert.equal(ctx.state.saveError, null, 'a successful save clears the error')
  assert.equal(errs.length, 2)
  await ctx.persistSettings({})
  assert.equal(errs.length, 2, 'an already-clear error is not re-rendered')
}

// Onboarding: finish() runs against a mocked dialog so its save outcome is observable
const onbBetween = (start, end) => {
  const from = onboardingJs.indexOf(start), to = onboardingJs.indexOf(end, from)
  assert(from >= 0 && to > from, `Could not find ${start}`)
  return onboardingJs.slice(from, to).trim()
}
function makeOnbCtx (saveImpl, loginImpl, closeOnLogin) {
  // Only the elements used by the Stores step. Replacing children detaches old buttons.
  const element = tag => ({
    tag, children: [], dataset: {}, setAttribute () {},
    appendChild (child) { child.parentElement = this; this.children.push(child) },
    replaceChildren () { this.children = [] },
    addEventListener (event, fn) { this[event] = () => fn({ currentTarget: this }) },
    contains (el) { return this === el || this.children.some(c => c.contains(el)) },
  })
  const body = element('div')
  const controls = () => body.children.flatMap(row => row.children)
  const errEl = { textContent: '' }
  const inner = { classList: { remove () {} }, removeAttribute () {} }
  const dialog = {
    removed: false,
    contains: el => body.contains(el),
    remove () { this.removed = true },
    classList: { remove () {} },
    querySelector: sel => {
      if (sel === '.onboarding-error') return errEl
      if (sel === '.onboarding-dialog') return inner
      if (sel === '.onboarding-content') return body
      if (sel.startsWith('[data-focus-key=')) return controls().find(c => sel === `[data-focus-key="${c.dataset.focusKey}"]`)
      return sel.startsWith('.onboarding-') ? element('div') : null
    },
  }
  const onbState = { settings: { onboarded: false }, accounts: {}, launchers: {}, onboardingOpen: true, page: 'free' }
  const calls = { save: 0, renderSettings: 0, loadData: 0, accounts: null }
  const ctx = vm.createContext({
    dialog, onbState, calls, errEl, saveImpl, loginImpl, closeOnLogin, step: 3,
    document: { createElement: element, removeEventListener () {}, getElementById: () => ({ querySelectorAll: () => [] }) },
    removeEventListener () {},
    window: {},
  })
  vm.runInContext([
    'var dialog = globalThis.dialog, returnFocus = null, saving = false, tourOverlay = null, saveFailed = false, launchersChanged = false',
    'let lastAnnouncedStep = 3',
    'const api = () => ({ state: onbState, launcherPreference, refreshLauncherPrefs, renderSettings: () => { calls.renderSettings++ }, setAccounts: a => { onbState.accounts = calls.accounts = a }, loadData: async () => { calls.loadData++ } })',
    'const state = onbState, deferRedraw = () => false, navigate = page => { calls.page = page }',
    between('const launcherOf ', '\nconst MOD_KEY'),
    between('function launcherPreference (', '\nfunction renderLauncherPrefs ('),
    'function fitDialog () {}',
    'window.api = { saveSettings: s => { calls.save++; return saveImpl(s) }, login: async key => { if (closeOnLogin) dialog = null; return loginImpl(key) }, launchers: async () => ({}) }',
    onbBetween('async function finish', '\n  function startTour'),
    onbBetween('const labels =', '\n  function start ()'),
  ].join('\n'), ctx)
  ctx.render()
  ctx.btn = controls().find(c => c.dataset.focusKey === 'account-steam')
  return { ctx, errEl, dialog, onbState, calls, controls }
}
{
  // Finishing with Browser must remove the launcher button even on already loaded cards.
  const native = { key: 'native', label: 'GOG Galaxy' }
  const { ctx, onbState, calls, controls } = makeOnbCtx(async s => { calls.saved = s.launcherGog })
  onbState.launchers = { gog: { options: [native], chosen: native } }
  const gog = () => ctx.launcherPreference('gog', 'launcherGog')
  assert.deepEqual(Array.from(gog().choices, c => c.key), ['auto', 'native', 'browser'])
  assert.equal(gog().selected, 'auto')
  onbState.settings.launcherGog = 'lutris'
  assert.equal(gog().selected, 'auto')
  assert.equal(onbState.settings.launcherGog, 'lutris')
  ctx.render()
  const select = controls().find(c => c.tag === 'select')
  assert.equal(select.value, 'auto')
  assert.equal(onbState.settings.launcherGog, 'lutris')
  select.value = 'browser'
  select.change()
  assert.equal(gog().selected, 'browser')
  const row = {}, webBtn = {
    parentElement: row,
    before (button) { row.button = button },
    focus () { ctx.document.activeElement = webBtn },
  }
  ctx.document.getElementById = () => ({ querySelectorAll: () => [row] })
  ctx.bindLauncherButton(webBtn, 'gog', () => ({ remove () { delete row.button } }))
  assert.ok(row.button)
  ctx.document.activeElement = row.button
  ctx.window.api.launchers = async () => ({ gog: { options: [native], chosen: calls.saved === 'browser' ? null : native } })
  await ctx.finish()
  assert.equal(onbState.launchers.gog.chosen, null)
  assert.equal(row.button, undefined)
  assert.equal(ctx.document.activeElement, webBtn, 'a removed launcher hands focus to its browser button')
  assert.equal(calls.page, undefined, 'launcher refresh must not replace the focused game')
  const focusedGame = ctx.document.activeElement = {}
  ctx.window.api.launchers = async () => ({ gog: { options: [native], chosen: native } })
  await ctx.refreshLauncherPrefs()
  assert.ok(row.button)
  assert.equal(ctx.document.activeElement, focusedGame)
}
{
  // a failed save keeps the dialog open, says so, and does not claim onboarded
  const { ctx, errEl, dialog, onbState, calls } = makeOnbCtx(() => Promise.reject('disk full'), () => Promise.resolve({}))
  await ctx.finish()
  assert.equal(calls.save, 1)
  assert.equal(dialog.removed, false, 'a failed save must not close the dialog')
  assert.equal(onbState.settings.onboarded, false, 'a failed save must not leave onboarded set')
  assert.equal(onbState.onboardingOpen, true)
  assert.match(errEl.textContent, /save/i, 'a failed save must say so')
  assert.equal(calls.renderSettings, 0)
  ctx.keydown({ key: 'Escape', preventDefault () {} })
  assert.equal(dialog.removed, true, 'a read-only config must not trap the user in the guide')
  assert.equal(calls.save, 1)
  assert.equal(onbState.settings.onboarded, false)
}
{
  // An edit after a failed Skip invalidates the Escape shortcut for that failed write.
  const writes = []
  const { ctx, controls, dialog, errEl, onbState } = makeOnbCtx(async settings => {
    writes.push(settings.launcherGog)
    if (writes.length === 1) throw Error('disk full')
  })
  onbState.settings.launcherGog = 'auto'
  onbState.launchers.gog = { options: [{ key: 'native', label: 'GOG Galaxy' }] }
  ctx.render()
  await ctx.finish()
  assert.match(errEl.textContent, /Couldn't save/)
  const select = controls().find(c => c.tag === 'select')
  select.value = 'browser'
  select.change()
  ctx.keydown({ key: 'Escape', preventDefault () {} })
  await new Promise(resolve => setImmediate(resolve))
  assert.deepEqual(writes, ['auto', 'browser'])
  assert.equal(errEl.textContent, '')
  assert.equal(dialog.removed, true)
  assert.equal(onbState.settings.onboarded, true)
}
{
  // A sale-theme save can read the shared settings before Finish gets its answer.
  let rejectFinish
  const writes = []
  const { ctx, onbState } = makeOnbCtx(s => {
    writes.push(s.onboarded)
    if (writes.length === 1) return new Promise((resolve, reject) => { rejectFinish = reject })
    return Promise.resolve()
  })
  const finishing = ctx.finish()
  await ctx.window.api.saveSettings(onbState.settings)
  rejectFinish('disk full')
  await finishing
  assert.deepEqual(writes, [true, false], 'only Finish can submit a pending completion')
  assert.equal(onbState.settings.onboarded, false)
}
{
  // a successful save closes as before
  const { ctx, errEl, dialog, onbState, calls } = makeOnbCtx(() => Promise.resolve(), () => Promise.resolve({}))
  await ctx.finish()
  assert.equal(calls.save, 1)
  assert.equal(dialog.removed, true)
  assert.equal(onbState.settings.onboarded, true)
  assert.equal(onbState.onboardingOpen, false)
  assert.equal(errEl.textContent, '')
}
{
  // Launcher discovery can stall after a successful save.
  const { ctx, dialog, calls } = makeOnbCtx(async () => {}, async () => ({}))
  let rejectDiscovery
  ctx.window.api.launchers = () => new Promise((resolve, reject) => { rejectDiscovery = reject })
  const finishing = ctx.finish()
  await new Promise(resolve => setImmediate(resolve))
  assert.equal(dialog.removed, true, 'launcher discovery must not block closing the guide')
  rejectDiscovery(new Error('unavailable'))
  await finishing
  assert.equal(calls.loadData, 1, 'reload with cached launchers after discovery fails')
}
{
  // Finish, Refresh all and a Settings click can all have launcher requests in flight.
  const { ctx, onbState } = makeOnbCtx(async () => {})
  const pending = []
  ctx.window.api.launchers = () => new Promise(resolve => pending.push(resolve))
  ctx.window.api.checkNow = async () => ({})
  ctx.document.getElementById = id => id.startsWith('page-') ? { querySelectorAll: () => [] } : null
  ctx.applyData = ctx.announceStatus = () => {}
  vm.runInContext(between('async function loadData (', '\n// Red box'), ctx)
  const finishing = ctx.finish()
  await new Promise(resolve => setImmediate(resolve))
  const forced = ctx.loadData(true)
  const settings = ctx.refreshLauncherPrefs()
  assert.equal(pending.length, 3)
  const browser = { gog: { chosen: null } }
  const galaxy = { gog: { chosen: { key: 'native', label: 'GOG Galaxy' } } }
  pending[2](browser)
  await settings
  pending[1](galaxy)
  await forced
  assert.equal(onbState.launchers, browser, 'an older forced refresh must not undo Settings')
  pending[0](galaxy)
  await finishing
  assert.equal(onbState.launchers, browser, 'an older guide refresh must not undo Settings')
}
{
  // Finish pressed twice while the first save is still in flight saves once
  let release
  const { ctx, dialog, calls } = makeOnbCtx(() => new Promise(r => { release = r }), () => Promise.resolve({}))
  const first = ctx.finish()
  await ctx.finish()
  release()
  await first
  assert.equal(calls.save, 1, 'Finish must not save twice')
  assert.equal(dialog.removed, true)
}
{
  // Sign-in finishing after the tour closed must not crash (it used to render() on a closed dialog)
  const { ctx, calls, errEl } = makeOnbCtx(() => Promise.resolve(), () => Promise.resolve({ steam: { name: 'kai' } }), true)
  await ctx.onboardingSignIn('steam', ctx.btn)
  assert.equal(calls.accounts?.steam?.name, 'kai')
  assert.equal(calls.loadData, 1, 'the new account\'s data loads even though the tour closed')
  assert.equal(ctx.dialog, null)
  assert.equal(errEl.textContent, '')
}
{
  // a rejected sign-in with the dialog open says so and restores the button
  const { ctx, errEl, calls } = makeOnbCtx(() => Promise.resolve(), () => Promise.reject('window closed'), false)
  await ctx.onboardingSignIn('steam', ctx.btn)
  assert.equal(errEl.textContent, 'Sign-in did not finish. You can try later in Settings.')
  assert.equal(ctx.btn.disabled, false)
  assert.equal(ctx.btn.textContent, 'Try again')
  assert.equal(calls.accounts, null)
}
{
  // The sign-in window can outlive the Stores step or even the guide itself.
  let cancel
  const { ctx, errEl } = makeOnbCtx(async () => {}, () => new Promise((resolve, reject) => { cancel = reject }))
  const pending = ctx.onboardingSignIn('steam', ctx.btn)
  ctx.dialog = { contains: () => false, querySelector: () => errEl }
  cancel('window closed')
  await pending
  assert.equal(errEl.textContent, '', 'the new guide must not report a previous sign-in error')
}
{
  // A slow login must still load the account, but leave the current step alone.
  const { ctx, calls } = makeOnbCtx(async () => {}, async () => ({ steam: { name: 'kai' } }))
  const pending = ctx.onboardingSignIn('steam', ctx.btn)
  ctx.step = 4
  await pending
  assert.equal(calls.loadData, 1)
  assert.ok(ctx.dialog.contains(ctx.btn), 'no redraw on another step')
}
{
  // a rejected sign-in after the dialog closed stays quiet
  const { ctx, errEl } = makeOnbCtx(() => Promise.resolve(), () => Promise.reject('window closed'), true)
  await ctx.onboardingSignIn('steam', ctx.btn)
  assert.equal(errEl.textContent, '')
}
{
  // One store's success must leave the other pending button able to report a failure.
  let cancel
  const { ctx, calls, controls, errEl } = makeOnbCtx(async () => {}, key => key === 'steam'
    ? Promise.resolve({ steam: { name: 'kai' } }) : new Promise((resolve, reject) => { cancel = reject }))
  const gog = controls().find(c => c.dataset.focusKey === 'account-gog')
  const first = ctx.btn.click()
  const second = gog.click()
  await first
  assert.ok(controls().some(c => c.textContent?.includes('signed in as kai')))
  assert.equal(calls.loadData, 1)
  cancel('window closed')
  await second
  assert.equal(gog.textContent, 'Try again')
  assert.match(errEl.textContent, /Sign-in did not finish/)
}
{
  let complete
  const { ctx, errEl, dialog } = makeOnbCtx(async () => { throw Error('disk full') }, () => new Promise(resolve => { complete = resolve }))
  const pending = ctx.btn.click()
  await ctx.finish()
  complete({ steam: { name: 'kai' } })
  await pending
  ctx.render()
  assert.match(errEl.textContent, /Couldn't save/)
  ctx.keydown({ key: 'Escape', preventDefault () {} })
  assert.equal(dialog.removed, true)
}

// the sidebar "Update to vX" box is not a live region: a newly offered version must be said once
// through #app-status (a repeat of the same version stays silent, a newer one is announced again)
{
  const appStatus = { textContent: '' }
  const box = { style: {} }, btn = { textContent: '', disabled: false }
  const api = { answer: null }
  const ctx = vm.createContext({
    document: { getElementById: id => id === 'app-status' ? appStatus : id === 'sidebar-update' ? box : id === 'btn-update' ? btn : null },
    state: { updateError: null },
    renderErrors: () => {},
    api,
  })
  vm.runInContext([
    between('function announceStatus (', '\n// a hidden live region'),
    'const window = { api: { checkUpdate: () => Promise.resolve(api.answer) } }',
    between('function updateAfterCheck (', '\nasync function checkUpdateNow'),
  ].join('\n'), ctx)
  const check = answer => { api.answer = answer; return vm.runInContext('checkUpdate()', ctx) }
  await check({ version: '0.10.0', canInstall: true })
  assert.equal(appStatus.textContent, 'Update to v0.10.0 available', 'a first offered update must be announced')
  assert.equal(box.style.display, 'block')
  assert.equal(btn.textContent, 'Update to v0.10.0')
  appStatus.textContent = ''
  await check({ version: '0.10.0', canInstall: true })
  assert.equal(appStatus.textContent, '', 'the same offered version must not be announced again on the next check')
  await check({ version: '0.11.0', canInstall: true })
  assert.equal(appStatus.textContent, 'Update to v0.11.0 available', 'a newer offered version must be announced')
  assert.equal(btn.textContent, 'Update to v0.11.0')
  await check(null) // up to date again: the offer is gone
  assert.equal(box.style.display, 'none')
  appStatus.textContent = ''
  await check({ version: '0.11.0', canInstall: true })
  assert.equal(appStatus.textContent, 'Update to v0.11.0 available', 'a version offered again after the offer went away must be announced')
}

// Countdowns: the d/h/soon split is the floor of the exact instant delta (never a wall-clock
// day count, which would shift across a DST night); relative durations keep this runnable any day
for (const [ms, label] of [[2.5 * 86400000, '2d left'], [86400000 + 60000, '1d left'], [86400000 - 60000, '23h left'], [5 * 3600000 - 60000, '4h left'], [3600000 + 60000, '1h left'], [3600000 - 60000, 'ending soon']]) {
  assert.equal(h.timeLeft(new Date(Date.now() + ms).toISOString()), label, String(ms))
}
assert.equal(h.timeLeft(new Date(Date.now() - 86400000).toISOString()), 'ended') // a day past, not a negative label
assert.equal(h.timeLeft('2026-12-31'), h.timeLeft('2026-12-31T00:00:00Z')) // a date-only string is UTC midnight
assert.equal(h.timeLeft('9999-12-31T00:00:00Z').endsWith('d left'), true)  // a far future date is still days
assert.equal(h.endDateLabel('2020-01-01T00:00:00Z'), 'Ended')              // long past, not "ending soon"

// Themes: every theme the JS offers has a CSS block (midnight is the :root default), and CSS has none the JS lacks
const css = readFileSync(new URL('../../renderer/style.css', import.meta.url), 'utf8')
const cssThemes = new Set([...css.matchAll(/html\[data-theme="([a-z]+)"\]/g)].map(m => m[1]))
const jsThemes = new Set([...Object.keys(h.BASE_THEMES), ...Object.keys(h.SALE_THEMES)])
for (const t of jsThemes) {
  if (t === 'midnight') { assert.equal(cssThemes.has('midnight'), false, 'midnight should be the :root default, not its own block'); continue }
  assert.equal(cssThemes.has(t), true, `theme "${t}" has no html[data-theme] block in style.css`)
}
for (const t of cssThemes) assert.equal(jsThemes.has(t), true, `style.css theme "${t}" is missing from BASE_THEMES/SALE_THEMES in app.js`)
assert.equal(jsThemes.has('midnight'), true) // and the root default is offered in Settings

// ─── Keyboard & screen-reader audit: static HTML the JS never rebuilds ───
const index = readFileSync(new URL('../../renderer/index.html', import.meta.url), 'utf8')
// icon-only buttons need an aria-label; a title alone is not reliably read by screen readers
assert.match(index, /id="btn-github"[^>]*aria-label="DealDrop on GitHub"/, 'icon-only GitHub titlebar button needs an aria-label')
// a click handler on a span is invisible to keyboard users: the signed-in store avatar opens the profile
assert.match(app, /const icoAttrs = a \? ` role="button" tabindex="0" aria-label="Open your \$\{STORES\[s\]\} profile" data-keyboard-action="activate"` : ''/, 'the clickable store avatar must be a named button reachable by keyboard')
assert.match(app, /class="acct-ico \$\{s\}"\$\{icoAttrs\}/, 'the store avatar must carry the keyboard-button attributes when signed in')
// loading, empty results and errors must reach a live region or they are never announced (7)
assert.match(index, /id="sidebar-errors"[^>]*role="alert"/, 'the sidebar error box must be announced')
assert.match(index, /id="wishlist-errors"[^>]*role="alert"/, 'wishlist source errors must be announced')
assert.match(index, /id="info-notice"[^>]*role="status"/, 'the hot-deals notice must be announced')
assert.match(index, /id="empty-wishlist"[^>]*role="status"/, 'the wishlist empty state must be announced')
assert.match(index, /id="empty-free"[^>]*role="status"/, 'the free-games empty state must be announced')
assert.match(index, /id="empty-storesales"[^>]*role="status"/, 'the store-sales empty state must be announced')
assert.match(index, /id="empty-deals"[^>]*role="status"/, 'the hot-deals empty state must be announced')
assert.match(app, /announceStatus\('Loading…'\)/, 'skeleton loading must reach the live status region')
// a hidden role="status" region doesn't announce the text it appears with: #app-status says it once, on first show
{
  const appStatus = { textContent: '' }, region = { style: { display: 'none' } }
  const ctx = vm.createContext({ document: { getElementById: id => id === 'app-status' ? appStatus : null } })
  vm.runInContext(between('function announceStatus (', '\nfunction renderSkeletons'), ctx)
  ctx.showEmptyState(region, 'Wishlist is empty.')
  assert.equal(appStatus.textContent, 'Wishlist is empty.', 'a newly shown empty state must be announced')
  assert.equal(region.style.display, 'flex')
  appStatus.textContent = ''
  ctx.showEmptyState(region, 'Wishlist is empty.')
  assert.equal(appStatus.textContent, '', 'an empty state already on screen must not be announced again on every redraw')
}
assert.equal((app.match(/showEmptyState\(emptyEl, /g) ?? []).length, 7, 'every empty-state branch must go through showEmptyState')

// ─── audit items that were already right, pinned as regression tests ───
// (1) every button and link has a name: the remaining icon-only buttons and the account buttons
assert.match(index, /id="btn-min"[^>]*aria-label="Minimize window"/)
assert.match(index, /id="btn-close"[^>]*aria-label="Close window"/)
assert.match(app, /\.acct-name'\)\?\.setAttribute\('aria-label'/)
assert.match(app, /\.acct-out'\)\?\.setAttribute\('aria-label'/)
assert.match(app, /\.acct-btn'\)\?\.setAttribute\('aria-label'/)
// (3) every <img> has an alt attribute; decorative art is alt="" with the game's name as adjacent text
for (const img of index.match(/<img\b[^>]*>/g) ?? []) assert.match(img, /\balt=/, img)
assert.match(app, /thumb\.alt\s*=\s*''/)
assert.match(onboardingJs, /image\.alt = ''/)
// (4) form fields have an aria-label
assert.match(index, /id="wishlist-search"[^>]*aria-label="Search wishlist games"/)
assert.match(index, /id="wishlist-sort"[^>]*aria-label="Sort wishlist games"/)
assert.match(index, /id="sales-search"[^>]*aria-label="Search store sale titles"/)
assert.match(index, /id="sales-sort"[^>]*aria-label="Sort store sales"/)
assert.match(index, /id="deals-search"[^>]*aria-label="Search hot deal titles"/)
assert.match(index, /id="deals-sort"[^>]*aria-label="Sort hot deals"/)
assert.match(index, /id="deals-shop"[^>]*aria-label="Filter hot deals by store"/)
// (5) dialogs: role, modal, a name, Escape closes, focus returns to the opener
assert.equal([...app.matchAll(/dialog\.setAttribute\('role', 'dialog'\)/g)].length, 2) // shortcuts + search
assert.equal([...app.matchAll(/dialog\.setAttribute\('aria-modal', 'true'\)/g)].length, 2)
assert.match(app, /dialog\.setAttribute\('aria-labelledby', 'shortcut-dialog-title'\)/)
assert.match(app, /dialog\.setAttribute\('aria-labelledby', 'search-dialog-title'\)/)
assert.match(app, /if \(e\.key === 'Escape'\) \{ e\.preventDefault\(\); closeSearchDialog\(\); return \}/)
assert.match(app, /if \(e\.key === 'Escape'\) \{ e\.preventDefault\(\); closeShortcutsDialog\(\); return \}/)
assert.equal([...app.matchAll(/returnFocus\?\.focus\?\.\(\)/g)].length, 2)
assert.match(onboardingJs, /role="dialog" aria-modal="true" aria-labelledby="onboarding-title"/)
assert.match(onboardingJs, /role="dialog" aria-modal="true" aria-labelledby="tour-title"/)
assert.match(onboardingJs, /if \(e\.key === 'Escape'\) \{\s*e\.preventDefault\(\)\s*if \(tourOverlay\) endTour\(\)/)
assert.match(onboardingJs, /returnFocus\?\.focus\?\.\(\)/)
// (6) tabs, filters and the search combobox expose the current choice
assert.match(app, /tab\.setAttribute\('aria-selected', String\(key === selected\)\)/)
assert.match(app, /el\.setAttribute\('aria-current', 'page'\)/)
assert.match(app, /button\.setAttribute\('aria-pressed', String\(Number\(button\.dataset\.minDiscount\) === minDiscount\)\)/)
assert.match(app, /b\.setAttribute\('aria-pressed', String\(s\.theme === key\)\)/)
assert.match(app, /input\.setAttribute\('role', 'combobox'\)/)
// (8) keyboard focus stays visible: the outline rule survives and nothing removes it
assert.match(css, /:focus-visible\{outline:2px solid var\(--acc\)/)
assert.match(onboardingCss, /:focus-visible\{outline:2px solid var\(--acc\)/)
assert.doesNotMatch(css, /outline:\s*(none|0\b)/)
assert.doesNotMatch(onboardingCss, /outline:\s*(none|0\b)/)

// ─── refresh queuing and deferred redraws ───
// a redraw while a price-target editor is open is deferred (the wishlist deal panel's post-await redraw uses this)
vm.runInContext(between('const deferRedraw', '\nfunction setAccounts') + '\nglobalThis.deferRedraw = deferRedraw', context)
assert.equal(context.deferRedraw(), false)
assert.equal(h.state.redrawPending, false)
context.document.querySelector = () => ({}) // an editor is open on the current page
assert.equal(context.deferRedraw(), true)
assert.equal(h.state.redrawPending, true)
context.document.querySelector = () => null
h.state.redrawPending = false
// a refresh asked for while one is running is queued and runs when that finishes (e.g. a sign-in landing mid-poll)
{
  const calls = []
  let resolveFetch
  context.window = { api: {
    launchers: async () => ({}),
    fetchData: () => { calls.push('fetch'); return new Promise(r => { resolveFetch = r }) },
    checkNow: async () => { calls.push('check'); return {} },
  } }
  for (const n of ['announceStatus', 'applyData', 'renderErrors', 'navigate', 'renderWishlist', 'renderFreeGames']) context[n] = () => {}
  vm.runInContext(between('let launcherRequest =', '\nfunction renderLauncherPrefs (') + '\n' +
    between('async function loadData (', '\n// Red box') + '\nglobalThis.loadData = loadData', context)
  assert.equal(h.state.refreshing, false)
  const first = context.loadData()
  assert.equal(h.state.refreshing, true)
  context.loadData(true) // mid-run request: queued, not dropped
  assert.equal(h.state.reloadPending, true)
  assert.deepEqual(calls, ['fetch'])
  resolveFetch({})
  await first
  await new Promise(r => setTimeout(r, 0))
  assert.deepEqual(calls, ['fetch', 'check']) // the queued refresh ran, forced
  assert.equal(h.state.refreshing, false)
  assert.equal(h.state.reloadPending, false)
  context.window.api.fetchData = async () => { calls.push('fetch'); return {} }
  await context.loadData()
  assert.deepEqual(calls, ['fetch', 'check', 'fetch']) // nothing queued: no extra run
  assert.equal(h.state.reloadPending, false)
}


// selecting another wishlist game (the deal panel) must not destroy an open price-target
// editor either: like a poll, its redraw is deferred while an editor is open
{
  let renders = 0, panelRenders = 0, panelShown = 0
  const editorOpen = {}
  const panel = { style: { set display (v) { if (v === 'block') panelShown++ } } }
  const ctx = vm.createContext({
    console,
    window: { api: { fetchWishlistGameDeals: async () => ({ appId: '440', gameName: 'TF2', steam: null, cheapest: null, checkedAt: 1 }) } },
    document: {
      querySelector: sel => sel.includes('.target-editor') ? editorOpen : null,
      getElementById: id => id === 'wishlist-deal-panel' ? panel : null,
    },
    state: { selectedWishlistDeal: null, page: 'wishlist', redrawPending: false },
    renderWishlist: () => { renders++ },
    renderWishlistDealPanel: () => { panelRenders++ },
  })
  vm.runInContext([
    between('const deferRedraw', '\nfunction setAccounts'),
    between('async function selectWishlistGame (', '\nfunction renderWishlistDealPanel'),
    'globalThis.selectWishlistGame = selectWishlistGame',
  ].join('\n'), ctx)
  await vm.runInContext("selectWishlistGame({ appId: '440', name: 'TF2' })", ctx)
  assert.equal(renders, 0, 'an open target editor defers the list redraw (the typed price survives)')
  assert.equal(panelRenders, 2, 'but the deal panel still updates (loading, then loaded) — the click is not ignored')
  assert.equal(panelShown, 2, 'and the panel is shown')
  assert.equal(ctx.state.redrawPending, true, 'the redraw runs when the editor closes')
  // without an editor open the whole wishlist renders immediately, as before
  ctx.document.querySelector = () => null
  ctx.state.redrawPending = false
  await vm.runInContext("selectWishlistGame({ appId: '440', name: 'TF2' })", ctx)
  assert.equal(renders, 2, 'no editor open: the list renders right away (loading, then loaded)')
  assert.equal(panelRenders, 2, 'no editor open: the panel is rendered by the list redraw, not separately')
}

// signing out from the sidebar while a price-target editor is open must not wipe it either:
// the post-sign-out redraw is deferred, like a poll's
{
  let navigations = 0
  const editorOpen = {}
  const ctx = vm.createContext({
    console,
    alert: () => {},
    STORES: { steam: 'Steam', gog: 'GOG', epic: 'Epic Games' },
    window: { api: { logout: async () => ({ steam: null, gog: null, epic: null }) } },
    document: { querySelector: sel => sel.includes('.target-editor') ? editorOpen : null },
    state: { page: 'wishlist', wishlist: [{ store: 'steam', appId: '440' }], redrawPending: false },
    setAccounts: () => {},
    updateBadges: () => {},
    renderErrors: () => {},
    navigate: () => { navigations++ },
  })
  vm.runInContext([
    between('const deferRedraw', '\nfunction setAccounts'),
    between('async function signOutStore (', '\nconst deferRedraw'),
    'globalThis.signOutStore = signOutStore',
  ].join('\n'), ctx)
  await vm.runInContext("signOutStore('steam')", ctx)
  assert.equal(navigations, 0, 'an open target editor defers the post-sign-out redraw (the typed price survives)')
  assert.equal(ctx.state.redrawPending, true, 'the redraw runs when the editor closes')
  assert.equal(ctx.state.wishlist.length, 0, 'the signed-out store\'s wishlist entries are still dropped')
  ctx.document.querySelector = () => null
  ctx.state.redrawPending = false
  await vm.runInContext("signOutStore('gog')", ctx)
  assert.equal(navigations, 1, 'no editor open: the page redraws right away')
}

// closing one of several open price-target editors must not flush the deferred redraw while
// another editor (and its typed price) is still open
{
  let navigations = 0
  let editorsOpen = 2 // querySelector sees this many .target-editor elements
  const mkEditor = () => ({ parentElement: { classList: { remove: () => {} } }, remove: () => { editorsOpen-- } })
  const mkBtn = () => ({ setAttribute: () => {}, focus: () => {}, closest: () => ({ id: 'list-wishlist-all' }), dataset: { targetKey: 'steam:440' } })
  const ctx = vm.createContext({
    console,
    document: {
      querySelector: sel => sel.includes('.target-editor') && editorsOpen > 0 ? mkEditor() : null,
      getElementById: () => null,
    },
    state: { page: 'wishlist', redrawPending: true },
    navigate: () => { navigations++ },
  })
  vm.runInContext([
    between('const deferRedraw', '\nfunction setAccounts'),
    between('function closeTargetEditor', '\nfunction makeTargetEditor'),
    'globalThis.closeTargetEditor = closeTargetEditor',
  ].join('\n'), ctx)
  const close = 'closeTargetEditor(EDITOR, BTN)'
  ctx.EDITOR = mkEditor(); ctx.BTN = mkBtn()
  vm.runInContext(close, ctx) // one of two editors closes
  assert.equal(navigations, 0, 'another editor is still open: the deferred redraw must not run yet')
  assert.equal(ctx.state.redrawPending, true, 'redrawPending stays set until the last editor closes')
  vm.runInContext(close, ctx) // the last editor closes
  assert.equal(navigations, 1, 'the last editor closing flushes the deferred redraw')
  assert.equal(ctx.state.redrawPending, false)
}

// saving one price-target editor while another is still open must not wipe the other's unsaved
// input: the redraw stays deferred (like closeTargetEditor) instead of running renderWishlist()
{
  const mkEl = () => {
    const el = {
      className: '', noValidate: false, tabIndex: 0, innerHTML: '', children: [], handlers: {},
      setAttribute () {}, append (...c) { this.children.push(...c) },
      addEventListener (t, fn) { (this.handlers[t] ??= []).push(fn) },
      querySelector (sel) { return sel === 'input' ? (this._input ??= { value: '', setAttribute () {}, focus () {} }) : null },
      remove () { this.removed = true; const i = openEditors.indexOf(this); if (i >= 0) openEditors.splice(i, 1) },
      focus () { this.focused = true },
      parentElement: null,
    }
    return el
  }
  let renders = 0, persists = 0, announced = ''
  const openEditors = [] // the .target-editor forms currently in the (mock) DOM
  const ctx = vm.createContext({
    state: { settings: { priceTargets: {} }, page: 'wishlist', redrawPending: false },
    document: {
      createElement: () => mkEl(),
      querySelector: sel => sel.includes('.target-editor') && openEditors.length > 0 ? mkEl() : null,
      getElementById: () => null,
    },
    targetKey: w => `${w.store}:${w.id}`,
    parseTarget: s => Number(s),
    fmt$: n => '$' + Number(n).toFixed(2),
    CSS: { escape: s => s },
    persistSettings: () => { persists++ },
    renderWishlist: () => { renders++ },
    announceStatus: m => { announced = m },
    closeTargetEditor: () => {},
  })
  vm.runInContext([
    between('const deferRedraw', '\nfunction setAccounts') + '\nglobalThis.deferRedraw = deferRedraw',
    between('function makeTargetEditor (', '\nconst NEW_TAG') + '\nglobalThis.makeTargetEditor = makeTargetEditor',
  ].join('\n'), ctx)
  const w = { store: 'steam', id: '1', name: 'Hades', priceInfo: { currency: 'USD', final: 10 } }
  const mkBtn = () => ({ closest: () => ({ id: 'list-wishlist-all' }), setAttribute () {}, focus () { this.focused = true }, dataset: { targetKey: 'steam:1' } })
  // two editors open: saving the first must not re-render (the second editor's typed price survives)
  const btn1 = mkBtn(), form1 = ctx.makeTargetEditor(w, btn1)
  openEditors.push(form1, mkEl()) // this editor plus one more still open in another row
  form1.parentElement = { classList: { remove () {} } }
  form1.querySelector('input').value = '5'
  form1.handlers.submit[0]({ preventDefault () {} })
  assert.equal(persists, 1)
  // the object lives in the vm realm, so compare its values, not deep-strict the prototype
  assert.equal(ctx.state.settings.priceTargets['steam:1'], 5)
  assert.equal(Object.keys(ctx.state.settings.priceTargets).length, 1)
  assert.equal(renders, 0, 'another editor is open: renderWishlist must not run and wipe its input')
  assert.equal(ctx.state.redrawPending, true, 'the redraw stays deferred until the last editor closes')
  assert.equal(form1.removed, true, 'the saved editor closes itself')
  assert.ok(announced.includes('Hades'))
  // the last editor open: its save must consume the pending redraw and re-render right away
  openEditors.length = 0
  const btn2 = mkBtn(), form2 = ctx.makeTargetEditor(w, btn2)
  openEditors.push(form2)
  form2.parentElement = { classList: { remove () {} } }
  form2.querySelector('input').value = '7'
  form2.handlers.submit[0]({ preventDefault () {} })
  assert.equal(renders, 1, 'no other editor open: the list re-renders to show the new target tag')
  assert.equal(ctx.state.redrawPending, false)
  assert.equal(ctx.state.settings.priceTargets['steam:1'], 7)
  const main = mkEl()
  ctx.document.getElementById = () => ({ querySelector: sel => sel === '[data-game-key="steam:1"]' ? main : null })
  const foreign = ctx.makeTargetEditor({ ...w, priceInfo: { currency: 'EUR' } }, mkBtn())
  foreign.parentElement = { classList: { remove () {} } }
  foreign.children.find(el => el.textContent === 'Clear').handlers.click[0]()
  assert.equal(main.focused, true, 'clearing a non-USD target returns focus to the game')
}

console.log('Renderer self-check passed (price targets, escaping, hidden titles, search ranking, filters, store filter, UI preference merge, claimed games (title keys), seen deals, wishlist seen per tab, list paging, next sale, refresh age, sale themes incl. a banner-less live sale, queued refresh, deferred redraw, J/K navigation, money and date labels, poll data signature, ProtonDB tiers, lowest-ever rule, sale keys, countdown thresholds, theme/CSS consistency, failed update check, failed-check empty states (wishlist, free games), sign-out failures, settings save failures, onboarding finish save and double-press, onboarding sign-in after close, keyboard/screen-reader audit: named buttons, keyboard-operable store avatar, announced loading/empty/error states, dialog roles and focus return, tab/filter state, img alts, field labels, focus outlines).')
