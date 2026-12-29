import { mkdirSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';

const patch = (added, removed) => ({ structuredPatch: [{ lines: [...Array(removed).fill('-old'), ...Array(added).fill('+new')] }] });
const edit = (file, added = 9, removed = 2) => ['Edit', { file_path: file, old_string: 'a', new_string: 'b' }, 'ok', patch(added, removed)];
const run = (command, description, output) => ['Bash', { command, description }, output];
const read = (file) => ['Read', { file_path: file }];
const find = (pattern) => ['Grep', { pattern }];

const asks = (question, ...choices) => ({ asks: { question, choices } });
const works = (...steps) => ({ steps });
const says = (answer) => ({ says: answer });
const fails = { fails: true };
const plans = (...plan) => ({ plan });

const finished = {
  tills: ['Read how the old tills round prices and write down where they differ from the new ones', 'They differ for three countries.'],
  vat: ['VAT for orders split over two warehouses', 'Each parcel now has its own VAT.'],
  images: ['Stop loading product images twice on the category page', 'The page loads half as much.'],
  slowest: ['Find the ten slowest requests of last week', 'Seven of them read the same table.'],
  index: ['Add the missing index on order lines', 'The slowest page takes 90 ms now.'],
  mails: ['Order confirmation mails arrive twice', 'A retry sent them again. It checks first now.'],
  gifts: ['Gift cards with a decimal comma', 'Both ways of writing it work.'],
  returns: ['Print return labels from the account page', 'Labels print on A4 and on a label printer.'],
  postcodes: ['Check postcodes for Ireland, Malta and Portugal', 'All three have a rule and a test.'],
  outlook: ['Receipts look broken in Outlook', 'They use tables again there.'],
  stock: ['Show the stock of the nearest shop', 'It asks for a place once.'],
  bundles: ['A bundle counts as one product in the reports', 'Reports count what is in it.'],
  logs: ['Remove card numbers from the logs', 'Only the last four digits are left.'],
  cookies: ['The cookie banner covers the Pay button', 'It sits above the footer now.'],
  currencies: ['Prices in Swiss francs end in 5 or 0', 'They round the way shops there do.'],
  restock: ['Tell people when something is back in stock', 'One mail each, and never at night.'],
  reviews: ['Import reviews from the old shop', '12,400 are in, and 80 had no product.'],
  filters: ['Keep the filters when someone goes back', 'They are in the address now.'],
  sitemap: ['Sitemap for all the product pages', 'It is split into nine files.'],
  fonts: ['Load two fonts instead of seven', 'Text shows 300 ms sooner.'],
  wishlist: ['Wish lists vanish after signing in', 'Both lists are put together now.'],
  sizes: ['Size charts for shoes and gloves', 'They open beside the photo.'],
  slots: ['Pick a delivery slot on Sundays', 'Sundays show where the carrier drives.'],
  fraud: ['Too many orders are held back as fraud', 'Two rules were too strict.'],
  parcels: ['Track parcels from all four carriers', 'Every carrier shows the same steps.'],
  discounts: ['Two discounts at once make a price negative', 'A price stops at zero.'],
  names: ['Names with an apostrophe fail at the carrier', 'They are sent as they are written.'],
  backup: ['Try to restore the backup of Sunday', 'It took 14 minutes, and all is there.'],
  banner: ['A banner for the last day to order', 'It goes by itself on the 23rd.'],
  phones: ['Phone numbers without a country code', 'The country comes from the address.'],
  tests: ['Tests that only fail on Mondays', 'They compared weeks from Sunday on.'],
  packing: ['Packing slips in the language of the order', 'Six languages, and English for the rest.'],
};
const [first, then] = [Object.keys(finished).slice(0, 14), Object.keys(finished).slice(14)];

const ways = [
  [['Find where it goes wrong', find('order')], ['Fix it and test it', edit('api/orders/mod.rs', 12, 4), run('cargo test', 'Run the tests', 'test result: ok. 41 passed; 0 failed')]],
  [['Look at how it works today', read('docs/shop.md')], ['Change the page', edit('web/shop/Page.tsx', 26, 8)], ['Try it on a phone', run('npm test shop', 'Test the page', 'Tests: 18 passed')]],
  [['Ask what others do', read('docs/others.md')]],
];

export const storefront = {
  ...Object.fromEntries(Object.entries(finished).map(([key, [title, answer]], at) => [key, { title, ...plans(...ways[at % ways.length]), ...says(answer) }])),
  december: { title: 'Get the storefront ready for December', starts: first, ...plans(
    ['Read what went wrong last year', read('docs/2025-12.md'), run('git log --since 2025-11-01 --oneline', 'List the fixes of last December', 'ok')],
    ['Split it into subthreads', edit('docs/december.md')],
  ), ...says('Fourteen subthreads are on what went wrong last year.') },
  more: { title: '', starts: then, ...plans(
    ['Collect what support heard this month', find('ticket'), read('support/november.csv')],
    ['Start a subthread for each', edit('docs/december.md')],
    ['Put their changes together', run('git merge --no-edit support', 'Merge what is finished', 'Merge made by the ort strategy.'), run('cargo test', 'Run all the tests', 'test result: ok. 412 passed; 0 failed')],
  ), ...says('All of it is merged, and the tests pass.') },
  rush: { title: '', starts: ['peak', 'queue', 'tillsdown'], helps: { 'How other shops handle a rush': [read('docs/rush.md'), find('waiting room')] }, ...plans(
    ['Measure what the shop can take', run('k6 run rush.js', 'Send it 400 orders a minute', 'p95 2.1 s, 3 of 9000 failed'), read('k6/rush.js')],
    ['Send only the open orders to the till', edit('api/orders/open.rs', 48, 12), edit('api/orders/mod.rs', 3, 1), run('cargo test orders', 'Test the orders', 'test result: ok. 38 passed; 0 failed')],
    ['Try it again with 400 orders', run('k6 run rush.js --out json', 'Send it 400 orders a minute again')],
    ['Write down what to do when it is too much'],
  ) },
  peak: { title: 'Cache the front page for signed-in people too', ...plans(
    ['Find what differs per person', find('current_user'), read('web/home/Page.tsx')],
    ['Load that part on its own', edit('web/home/Greeting.tsx', 31, 0), edit('web/home/Page.tsx'), run('npm test home', 'Test the front page', 'Tests: 1 failed, 23 passed'), edit('web/home/Page.tsx'), run('npm test home', 'Test the front page', 'Tests: 24 passed')],
    ['Measure it with the cache on', run('npx autocannon localhost:3000', 'Load the front page 5,000 times')],
    ['Turn it on for everybody'],
  ) },
  queue: { title: 'A waiting room for when the shop is full', ...plans(
    ['Pick how people wait', read('docs/waiting.md')],
    ['Build the page', edit('web/wait/Page.tsx', 74, 0)],
  ), ...asks('Who gets in first when the shop is full?', 'Who came first', 'Who has something in the cart') },
  tillsdown: { title: 'Take orders while the till is down', ...works(read('api/till/client.rs'), find('fn send_order'), edit('api/till/outbox.rs'), run('cargo test outbox', 'Test the outbox')) },
  checkout: { title: 'Rewrite the checkout', said: 'Rewrite the checkout', waits: ['cartapi', 'payment'], starts: ['cartapi', 'cartpage', 'payment', 'oldcarts', 'checkoutdocs'] },
  cartapi: { title: 'Cart API', ...works(read('api/cart/mod.rs'), run('cargo test cart'), find('fn total'), edit('api/cart/prices.ts')), starts: ['loadtest', 'rounding'] },
  loadtest: { title: 'Load test the cart', ...works(read('k6/cart.js'), run('k6 run cart.js')) },
  rounding: { title: 'Price rounding', ...asks('Round each line, or only the total?', 'Each line', 'Only the total') },
  cartpage: { title: 'Cart page', ...asks('What should an empty cart show?', 'Popular products', 'The last order'), starts: ['emptycart', 'keyboard'] },
  emptycart: { title: 'Drawing for an empty cart', ...says("There are three drawings. I'd take the second.") },
  keyboard: { title: 'Tab order in the cart', ...says('Tab now follows the page.') },
  payment: { title: 'Payment step', helps: { 'What Stripe says about retries': [read('docs/stripe/webhooks.md'), read('api/pay/retry.rs')] }, ...works(read('web/checkout/Pay.tsx'), run('npm test'), edit('web/checkout/Payment.tsx')), starts: ['applepay', 'webhooks', 'secure'] },
  applepay: { title: 'Apple Pay', ...works(find('ApplePaySession'), read('docs/apple-pay.md')) },
  webhooks: { title: 'Stripe webhooks', ...fails },
  secure: { title: '3-D Secure', ...says('It works with every test card.') },
  oldcarts: { title: 'Copy old carts over', ...says('All carts are copied.') },
  checkoutdocs: { title: 'Docs for the new checkout', ...says("It's one page, with an example.") },
  search: { title: 'Faster product search', ...works(edit('search/rank.rs'), run('npm run bench -- search')), starts: ['nightly', 'typos', 'synonyms', 'lastweek'] },
  nightly: { title: 'Index products nightly', ...says('It runs at 3:00.') },
  typos: { title: 'Find products despite typos', ...works(read('search/index.rs'), run('cargo test fuzzy'), edit('search/fuzzy.rs')) },
  synonyms: { title: 'Synonyms from support tickets', ...says('I found 40 that people really use.') },
  lastweek: { title: 'Compare with last week', waits: [] },
  release: { title: 'Release 4.2', waits: ['safari'], starts: ['changelog', 'safari', 'android', 'store'] },
  changelog: { title: 'Write the changelog', ...says('It has 14 changes.') },
  safari: { title: 'Try it in Safari', ...works(read('e2e/pay.spec.ts'), run('npx playwright test --project=webkit')) },
  android: { title: 'Try it on Android', ...asks('The keyboard hides Pay on small phones. Is that a blocker?', 'Yes, fix it first', 'Ship it') },
  store: { title: 'Screenshots for the store', ...says('All six are ready.') },
  coupon: { title: 'Checkout forgets the coupon', helps: { 'Try it with two coupons': [read('web/cart/Coupon.tsx'), run('npm test coupon')] }, ...works(read('api/coupon.rs'), run('cargo test coupon'), read('api/cart/merge.rs'), edit('api/coupon.test.ts')) },
  photos: { title: 'Smaller product photos', ...says('They are a third of the size now.') },
  dark: { title: 'Dark mode for receipts', ...says('Receipts follow the system now.') },
  node: { title: 'Upgrade to Node 24', ...fails },
  staging: { title: 'Why is staging slow?', ...says('Its disk was full.') },
  sku: { title: 'Rename the SKU fields', ...asks('Can I drop the old column now?') },
  footer: { title: 'Footer links', ...says('They all work.') },
  iosapp: { title: 'Try the coupon in the iOS app', on: 'macbook', said: 'Build the iOS app from this commit', prompt: 'Build the iOS app from this commit. Add a coupon, sign in, and see if it stays.', pace: 6000, ...plans(
    ['Build the app', run('xcodebuild -scheme Storefront', 'Build the iOS app', 'BUILD SUCCEEDED')],
    ['Add a coupon and sign in', run('idb ui tap 201 640', 'Tap Sign in', 'ok')],
  ), ...says('The coupon is still there after signing in. I tried it on a simulated iPhone 17 Pro and iPhone Duo.') },
  lost: { title: '', said: 'The checkout forgets the coupon', writes: { 'web/cart/coupon.ts': 'export const keep = (coupon, cart) => ({ ...cart, coupon });\n' }, ...plans(
    ['Find where the coupon goes', find('coupon'), read('api/cart/merge.rs')],
    ['Keep it when someone signs in', edit('api/cart/merge.rs', 14, 3)],
    ['Test it', run('cargo test coupon', 'Test the coupon', 'test result: ok. 9 passed; 0 failed')],
  ), ...says("Signing in made a new cart, without the coupon. It's kept now, and a test checks it.") },
  onmac: { title: '', said: 'Try it in the iOS app, on my Mac', starts: ['iosapp'], tells: 'A subthread on your Mac is on it.', waits: ['iosapp'] },
};

export const known = (words) => storefront[/#(\w+)/.exec(words)?.[1]] ?? Object.values(storefront).find(({ said }) => said && words.includes(said));

export async function works_on(it, { tool, step, say, end, message, wait, folder }) {
  const started = {};
  for (const [file, text] of Object.entries(it.writes ?? {})) {
    mkdirSync(dirname(join(folder, file)), { recursive: true });
    writeFileSync(join(folder, file), text);
  }
  for (const key of it.starts ?? []) {
    const { title, on, prompt } = storefront[key];
    for (let tries = 0; !started[key] && tries < 40; tries += 1) {
      if (tries) await wait(500);
      const said = await tool('thread_start', { title, prompt: prompt ?? `${title} #${key}`, ...(on && tries < 2 && { on }) });
      const text = said?.content?.[0]?.text ?? '';
      try {
        started[key] = JSON.parse(text)?.thread;
      } catch {
        started[key] = / as ([\w-]+)\./.exec(text)?.[1];
      }
    }
  }
  const plan = it.plan ?? [];
  for (const [at, [content, ...steps]] of plan.entries()) {
    const items = plan.map(([content], of) => ({ content, status: of < at ? 'completed' : of === at ? 'in_progress' : 'pending' }));
    await tool('plan_update', { items, scope: 'continuation' });
    for (const [name, input, output, detail] of steps) {
      const goes_on = !it.says && !it.asks && at === plan.length - 2 && input === steps.at(-1)[1];
      await step(name, input, output ?? 'ok', goes_on ? 3_000_000 : (it.pace ?? 900), detail);
    }
  }
  if (it.waits) {
    const threads = it.waits.map((key) => started[key]);
    await tool('wait', threads.length ? { for: 'threads', threads, deadline: '2h' } : { for: 'time', deadline: '40m' });
    await say(it.tells ?? "I'll carry on when they're done.");
    return end();
  }
  for (const [description, steps] of Object.entries(it.helps ?? {})) {
    const id = `toolu_helper_${description.length}`;
    const call = (id, name, input, of) => message({ type: 'assistant', parent_tool_use_id: of ?? null, message: { id: `msg_${id}`, content: [{ type: 'tool_use', id, name, input }] } });
    call(id, 'Task', { description });
    for (const [at, [name, input]] of steps.entries()) {
      call(`${id}_${at}`, name, input, id);
      if (at === steps.length - 1) break;
      await wait(500);
      const content = [{ type: 'tool_result', tool_use_id: `${id}_${at}`, content: 'ok' }];
      message({ type: 'user', parent_tool_use_id: id, message: { role: 'user', content } });
    }
  }
  if (it.fails) return end({ is_error: true, result: 'Overloaded' });
  if (it.asks) {
    await tool('user_ask', it.asks);
    return end();
  }
  const steps = it.steps ?? (it.plan ? [] : [read('README.md')]);
  for (const [at, [name, input, output, detail]] of steps.entries()) {
    const is_last = it.steps && at === steps.length - 1;
    await step(name, input, output ?? 'ok', is_last ? 3_000_000 : 1500, detail);
  }
  await say(it.says);
  end();
}
