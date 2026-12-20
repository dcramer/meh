const edit = (file) => ['Edit', { file_path: file, old_string: 'a', new_string: 'b' }];
const run = (command) => ['Bash', { command }];
const read = (file) => ['Read', { file_path: file }];
const find = (pattern) => ['Grep', { pattern }];

const asks = (question, ...choices) => ({ asks: { question, choices } });
const works = (...steps) => ({ steps });
const says = (answer) => ({ says: answer });
const fails = { fails: true };

export const storefront = {
  checkout: { title: 'Rewrite the checkout', waits: ['cartapi', 'payment'], starts: ['cartapi', 'cartpage', 'payment', 'oldcarts', 'checkoutdocs'] },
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
};

export const known = (words) => storefront[/#(\w+)/.exec(words)?.[1]];

export async function works_on(it, { tool, step, say, end, message, wait }) {
  const started = {};
  for (const key of it.starts ?? []) {
    const { title } = storefront[key];
    const said = await tool('thread_start', { title, prompt: `${title} #${key}` });
    started[key] = / as ([\w-]+)\./.exec(said?.content?.[0]?.text)?.[1];
  }
  if (it.waits) {
    const threads = it.waits.map((key) => started[key]);
    await tool('wait', threads.length ? { for: 'threads', threads, deadline: '2h' } : { for: 'time', deadline: '40m' });
    await say("I'll carry on when they're done.");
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
    await tool('ask_user', it.asks);
    return end();
  }
  const steps = it.steps ?? [read('README.md')];
  for (const [at, [name, input]] of steps.entries()) {
    const is_last = it.steps && at === steps.length - 1;
    await step(name, input, 'ok', is_last ? 3_000_000 : 1500);
  }
  await say(it.says);
  end();
}
