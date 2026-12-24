// Live data from S.live; switches bound to settings.
import { h, card, switchEl, button, buttons, dot, swap, roll, api, toast, animateNumber, enterList, clock, S } from '../app.js';
import { chaliceLine } from './items.js';

const QUICK = [['Anti-AFK', 'anti_afk'], ['Aura clips', 'clip_on'], ['Keep aura on', 'equip_on'],
  ['Reconnect', 'auto_reconnect'], ['Auto SC and BR', 'auto_items'], ['Auto pop', 'pop_on'],
  ['Fishing', 'fish_on'], ['Merchant buying', 'collect_on'], ['Eden detector', 'eden_on']];
const WASH = 0.07;
let el = {};

export default {
  render(root, head) {
    el.clock = h('span', { class: 'n' });
    head.append(h('span', { class: 'clock' }, el.clock));

    el.washes = [h('div', { class: 'wash', 'aria-hidden': 'true' }), h('div', { class: 'wash', 'aria-hidden': 'true' })];
    el.dot = h('span', { class: 'now-dot', 'aria-hidden': 'true' });
    el.name = h('span', { class: 'now-name' });
    el.since = h('span', { class: 'now-since' });
    el.state = h('div', { class: 'now-state' });
    el.boostList = h('span', { class: 'cb' });
    el.boostSum = h('span');
    el.boostLeft = h('span', { class: 'n' });
    el.boost = h('div', { class: 'now-boost' }, h('span', { text: 'Chalice' }), el.boostList, el.boostSum, el.boostLeft);
    el.alts = h('dd', { class: 'n' });
    el.altsBox = h('dl', { class: 'now-stats' }, h('dt', { text: 'Other accounts' }), el.alts);
    const now = card({ cls: 'pad now' }, el.washes,
      h('div', { class: 'now-top' },
        h('div', {},
          h('h2', { class: 'now-label', text: 'Biome now' }),
          h('div', { class: 'now-line' }, el.dot, el.name, el.since),
          el.state, el.boost),
        el.altsBox));

    el.recent = h('div');
    el.hook = h('span');
    el.hookDot = dot('#5b5b60');
    const recent = card({ cls: 'pad recent' },
      h('h2', { class: 'h', style: 'margin-top:0;margin-bottom:8px', text: 'Recent biomes' }),
      el.recent,
      h('div', { class: 'hook' },
        h('h3', { class: 'h', style: 'margin:0 0 8px', text: 'Discord' }),
        h('div', { class: 'hook-line' }, el.hookDot, el.hook),
        buttons(button('Send a test', async () => { await api.do('hook_test'); toast('Test sent, look in Discord'); }))));

    el.count = h('span', { class: 'meta n' });
    el.tiles = QUICK.map(([label, key]) => {
      const tile = h('label', { class: 'tg' }, h('span', { text: label }), switchEl(key, label));
      tile._key = key;
      return tile;
    });
    const auto = card({ cls: 'pad' },
      h('h2', { class: 'h', style: 'margin-top:0;margin-bottom:12px' }, 'Automation', el.count),
      h('div', { class: 'auto-grid', style: 'padding-bottom:0' }, el.tiles));

    root.append(h('div', { class: 'dash' }, now, recent, auto));
  },

  tick(s) {
    const L = s.live;
    roll(el.clock, clock(L.run_s));
    const name = L.biome || (L.running ? 'Waiting for a biome' : 'Not running');
    if (el.name.textContent !== name) {
      const first = !el.name.textContent;
      const change = () => { el.name.textContent = name; el.dot.style.background = L.biome_colour; };
      first ? change() : swap(el.name.parentElement, change);
      const [a, b] = el.washes;              // cross-fade the tint: the hidden layer takes the new colour
      b.style.background = L.biome_colour;
      b.style.opacity = L.biome ? WASH : 0;
      a.style.opacity = 0;
      el.washes.reverse();
    }
    const gone = L.biome_since;
    el.since.textContent = !gone ? '' : gone >= 60 ? `for ${Math.floor(gone / 60)} min` : `for ${gone} s`;
    el.state.textContent = L.running ? L.phase : 'Press Start or F1';
    el.altsBox.hidden = L.alts_running === null || L.alts_running === undefined;
    animateNumber(el.alts, L.alts_running ?? 0);
    el.boost.hidden = !L.chalice?.active.length;
    if (!el.boost.hidden) chaliceLine(L.chalice, el.boostList, el.boostSum, el.boostLeft);

    enterList(el.recent, L.recent.length ? L.recent : [null], r => r ? r.at + r.name : '', r => r
      ? h('div', { class: 'rb' }, dot(r.colour), h('span', { text: r.name }), h('span', { class: 'n', text: r.at }))
      : h('div', { class: 'empty', text: 'Biomes show up here once a run starts' }));

    el.hook.textContent = L.webhook_set ? 'Webhook set' : 'No webhook yet: add it in Discord and server';
    el.hookDot.style.background = L.webhook_set ? 'var(--good)' : '#5b5b60';
    let on = 0;
    for (const t of el.tiles) {
      const v = !!s.settings[t._key];
      on += v;
      t.classList.toggle('off', !v);
    }
    el.count.textContent = `${on} of ${el.tiles.length} on`;
  },
};
