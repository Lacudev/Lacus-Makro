// Accounts page part: finds, your own biomes, detection speed.
import { h, card, select, button, buttons, dot, enterList, api, toast, S } from '../app.js';
import { cap } from './macro.js';

let el = {};
const STAGES = [['detect', 'Log line to read'], ['cycle', 'One pass over every log'], ['webhook', 'Found to posted']];
const input = (label, props = {}) => h('input', { class: 'in', spellcheck: 'false', autocomplete: 'off', 'aria-label': label,
  style: 'width:100%;text-align:left', ...props });
const hex = n => '#' + n.toString(16).padStart(6, '0');

async function save(key, v, ok) {
  try { await api.set(key, v); if (ok) toast(ok, 'good'); return true; }
  catch (e) { toast(cap(e.message), 'bad', 5000); return false; }
}

function biomeForm() {                    // add or change one of your own biomes
  const name = input('Biome name', { placeholder: 'Biome name' });
  const colour = h('input', { class: 'in', type: 'color', value: '#3ba55d', 'aria-label': 'Colour', style: 'width:64px' });
  const pic = input('Picture link', { placeholder: 'Picture link (https://), optional' });
  const mins = input('Minutes it lasts', { placeholder: 'Minutes it lasts, optional', inputmode: 'numeric' });
  const form = h('form', { class: 'add', autocomplete: 'off' }, h('div', { class: 'line' }, name, colour), pic, mins,
    buttons(h('button', { class: 'b2 yes', type: 'submit', text: 'Save biome' })));
  form.addEventListener('submit', async e => {
    e.preventDefault();
    const key = name.value.trim().toUpperCase();
    if (!key) { toast('Type the biome name first', 'bad'); return; }
    const all = { ...(S.settings.multi_biomes || {}) };
    all[key] = { colour: colour.value, thumb: pic.value.trim(), timer: Math.round(60 * (parseFloat(mins.value) || 0)) };
    if (await save('multi_biomes', all, `${cap(key.toLowerCase())} saved`)) { name.value = pic.value = mins.value = ''; }
  });
  return form;
}

export default {
  build() {
    el.biomes = h('div', { class: 'servers' });
    el.merchants = h('div', { class: 'servers' });
    const found = card({ cls: 'pad' },
      h('div', { class: 'head' }, h('h2', { class: 'h', text: 'Found' }), buttons(select('multi_found_window', { label: 'Time' }))),
      el.biomes, el.merchants);

    el.own = h('div', { class: 'servers' });
    const own = card({ cls: 'pad' }, h('h2', { class: 'h', style: 'margin-top:0', text: 'Your biomes' }),
      h('p', { class: 'hp', text: 'Colour, picture and timer for new biomes or ones you want to look different in webhooks' }),
      biomeForm(), el.own);

    el.timing = h('div', { class: 'servers' });
    const speed = card({ cls: 'pad' }, h('h2', { class: 'h', style: 'margin-top:0', text: 'Detection speed' }), el.timing);
    return [found, own, speed];
  },

  tick(s) {
    const L = s.live;
    const f = L.hooks_found || {};
    for (const [box, kind, none] of [[el.biomes, 'biome', 'No biome found in this time'], [el.merchants, 'merchant', 'No merchant found in this time']]) {
      const got = f[kind] || [];
      enterList(box, got.length ? [got] : [null], g => g ? g.map(x => x.join(' ')).join('\n') : '', g => g
        ? h('div', { class: 'srv two' }, h('span', { class: 'id', text: cap(kind) + 's' }),
          h('span', { class: 'who', text: g.map(([n, c]) => `${n} ${c}`).join('   ') }))
        : h('p', { class: 'empty', text: none }));
    }

    const own = Object.entries(s.settings.multi_biomes || {});
    enterList(el.own, own.length ? own : [null], b => b ? JSON.stringify(b) : '', b => b
      ? h('div', { class: 'srv two' }, h('span', { class: 'biome' }, dot(b[1].colour || hex(0x3ba55d)), cap(b[0].toLowerCase())),
        h('span', { class: 'line' }, h('span', { class: 'who', text: b[1].timer ? `lasts ${Math.round(b[1].timer / 60)} min` : '' }),
          button('Remove', async () => {
            const all = { ...(S.settings.multi_biomes || {}) };
            delete all[b[0]];
            await save('multi_biomes', all, 'Biome removed');
          })))
      : h('p', { class: 'empty', text: 'None yet' }));

    const t = L.hooks_timing || {};
    const rows = STAGES.filter(([k]) => t[k]);
    enterList(el.timing, rows.length ? rows : [null], r => r ? r[0] : '', r => r
      ? h('div', { class: 'srv two', 'data-k': r[0] }, h('span', { class: 'id', text: r[1] }), h('span', { class: 'who n' }))
      : h('p', { class: 'empty', text: 'Nothing timed yet: starts with a run' }));
    for (const r of el.timing.querySelectorAll('[data-k]')) {
      const x = t[r.dataset.k];
      r.lastChild.textContent = `now ${x.last} ms   typical ${x.p50} ms   slow ${x.p95} ms   worst ${x.max} ms`;
    }
  },
};
