// Accounts page: Roblox website tools, run as each account.
import { h, card, row, button, buttons, api, toast, S } from '../app.js';
import { ask } from './macro.js';

let el = {};

async function run(action, args) {
  const what = await api.do(action, args);
  toast(`Started ${what}`, 'good');
}

export default {
  build() {
    el.names = h('textarea', { class: 'in', rows: 3, spellcheck: 'false', autocomplete: 'off', 'aria-label': 'Players',
      placeholder: 'Usernames or user ids, one per line or comma separated', style: 'width:100%;text-align:left;resize:vertical' });
    const block = unblock => button(unblock ? 'Unblock' : 'Block', async () => {
      const n = el.names.value.split(/[\s,;]+/).filter(Boolean).length;
      if (!n) { toast('Type some players first', 'bad'); return; }
      if (await ask(unblock ? 'Unblock players' : 'Block players',
        `${unblock ? 'Unblock' : 'Block'} ${n} player${n > 1 ? 's' : ''} on every account? One at a time, so it takes a while.`,
        unblock ? 'Unblock' : 'Block')) await run('web_block', { names: el.names.value, unblock });
    });
    el.create = h('input', { class: 'sw', type: 'checkbox', 'aria-label': 'Make a private server where there is none' });
    el.price = h('input', { class: 'in n', inputmode: 'numeric', value: '0', 'aria-label': 'Private server price in Robux', style: 'width:72px' });
    const grab = button('Get links', async () => {
      const make = el.create.checked;
      const price = parseInt(el.price.value, 10);
      if (make && !(price >= 0)) { toast('Price is a whole number of Robux', 'bad'); return; }
      if (make && !await ask('Make private servers',
        `Each alt with no private server buys one at ${price} Robux. Roblox refuses if the price is not exactly ${price}. Robux spent is not given back.`,
        `Buy at ${price} Robux`)) return;
      await run('web_links', make ? { create: true, price } : {});
      el.create.checked = false;          // per run: never left on
    });
    el.out = h('div', { class: 'hp', style: 'white-space:pre-wrap;margin-top:8px' });
    return [card({ title: 'Roblox website' },
      row('Block players', 'On every account', h('div', { class: 'sub' }, el.names, buttons(block(false), block(true)))),
      row('Private server links', 'Finds each alt\'s own private server and saves its link, so the alt joins it. Alts with a link already are skipped',
        h('div', { class: 'sub' }, h('div', { class: 'line' }, el.create, 'Buy one where there is none, at', el.price, 'Robux'), buttons(grab))),
      el.out)];
  },

  tick(s) {
    if (!el.out) return;
    const j = s.live.web_job || {};
    const text = [j.busy ? `Working: ${j.what}…` : '', ...(j.lines || [])].filter(Boolean).join('\n');
    if (el.out.textContent !== text) el.out.textContent = text;
  },
};
