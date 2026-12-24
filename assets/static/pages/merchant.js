// Merchants and Eden: detection, collection, shopping list per merchant, Eden detector.
import { calibrator } from '../calibrate.js';
import { h, card, row, toggle, switchEl, text, chips, button, sub, animate, animateNumber, swap, enterList, toast, modal, api, S, META } from '../app.js';

const X = '<svg width="14" height="14" viewBox="0 0 14 14" fill="none" stroke="currentColor" stroke-width="1.5" ' +
  'stroke-linecap="round" aria-hidden="true"><path d="M3.5 3.5l7 7M10.5 3.5l-7 7"/></svg>';
let el = {};

const lists = () => S.settings.buy_items || {};
const items = () => lists()[el.m] || {};
const fail = e => toast(e.message[0].toUpperCase() + e.message.slice(1), 'bad', 5000);

async function save(next) {
  try { draw(await api.set('buy_items', { [el.m]: next })); return true; }
  catch (e) { fail(e); draw(); return false; }
}

async function add(name) {
  name = name.trim().replace(/\s+/g, ' ');
  if (!name) return;
  const have = items();
  if (Object.keys(have).some(n => n.toLowerCase() === name.toLowerCase()) || await save({ ...have, [name]: '' }))
    el.add.value = '';
}

async function usePreset(name) {      // replaces this merchant's list
  const want = META.settings.buy_items?.presets?.[el.m]?.[name];
  if (!want) return;
  if (Object.keys(items()).length && !await modal({ title: 'Load preset', text: `Replace ${el.m}'s list with ${name}?`,
    buttons: [['Cancel', false], ['Replace', true]] })) return;
  save(Object.fromEntries(want.map(n => [n, ''])));
}

async function remove(name, r) {
  const next = { ...items() };
  delete next[name];
  const out = animate(r, [{ opacity: 1, transform: 'none' }, { opacity: 0, transform: 'translateX(8px)' }],
    { duration: 160, fill: 'forwards' });
  try {
    const v = await api.set('buy_items', { [el.m]: next });
    await out?.finished;
    draw(v);
  } catch (e) { out?.cancel(); fail(e); }
}

function itemRow(name) {
  const qty = h('input', { class: 'in n', inputmode: 'numeric', placeholder: 'all', 'aria-label': name + ' amount' });
  qty.addEventListener('keydown', e => e.key === 'Enter' && qty.blur());
  qty.addEventListener('change', () => {
    const t = qty.value.replace(/[,\s]/g, '');
    const q = t === '' ? '' : /^\d+$/.test(t) && +t > 0 ? +t : NaN;
    if (Number.isNaN(q)) { qty.value = items()[name] ?? ''; toast('Amount is a whole number, or empty for all', 'bad'); return; }
    save({ ...items(), [name]: q });
  });
  const x = h('button', { class: 'shop-x', type: 'button', 'aria-label': 'Remove ' + name, title: 'Remove' });
  x.innerHTML = X;
  const r = h('div', { class: 'shop-it' }, h('span', { text: name, title: name }), qty, x);
  x.addEventListener('click', () => remove(name, r));
  r._qty = qty;
  return r;
}

function tabs() {                   // one list per merchant, thumb slides to the picked one
  const names = (META.settings.buy_items?.choices || []).map(c => c[0]);
  el.m = names[0];
  const thumb = h('span', { class: 'sg-thumb', 'aria-hidden': 'true' });
  el.tabs = names.map(m => h('button', { class: 'sg-b', type: 'button', 'data-v': m, 'aria-pressed': String(m === el.m) },
    m, h('span', { class: 'sg-n' })));
  const box = h('div', { class: 'sg', role: 'group', 'aria-label': 'Shopping list for', style: `--n:${names.length}` }, thumb, el.tabs);
  box.addEventListener('click', e => {
    const b = e.target.closest('.sg-b');
    if (!b || b.dataset.v === el.m) return;
    el.m = b.dataset.v;
    el.tabs.forEach(t => t.setAttribute('aria-pressed', String(t === b)));
    thumb.style.transform = `translateX(${el.tabs.indexOf(b) * 100}%)`;
    swap(el.list, () => { el.list._filled = false; el.list.replaceChildren(); el.names = null; draw(); });
  });
  return box;
}

function draw(v = lists()) {
  const mine = v[el.m] || {};
  const names = Object.keys(mine);
  const key = el.m + '\n' + names.join('\n');
  if (key !== el.names) {
    el.names = key;
    enterList(el.list, names.length ? names : [''], n => n,
      n => n ? itemRow(n) : h('div', { class: 'empty', text: `Nothing on ${el.m}'s list yet` }));
    el.pick.replaceChildren(h('option', { value: '', text: 'List' }),
      ...(META.settings.buy_items?.items || []).filter(n => !(n in mine)).map(n => h('option', { value: n, text: n })));
    const presets = Object.keys(META.settings.buy_items?.presets?.[el.m] || {});
    el.preset.replaceChildren(h('option', { value: '', text: 'Preset' }), ...presets.map(n => h('option', { value: n, text: n })));
    el.preset.hidden = !presets.length;
    el.count.hidden = el.head.hidden = !names.length;
    animateNumber(el.num, names.length);
  }
  for (const t of el.tabs) t.lastChild.textContent = Object.keys(v[t.dataset.v] || {}).length || '';
  for (const r of el.list.children)
    if (r._qty && document.activeElement !== r._qty) r._qty.value = mine[r._key] ?? '';
  el.json = JSON.stringify(v);
}

export default {
  render(root) {
    root.classList.add('cols', 'shop');
    META.settings.collect_merchants?.choices.sort();   // tk builds them backwards; it shows Jester, Mari

    el.add = h('input', { class: 'in', placeholder: 'Item name', 'aria-label': 'Item name', spellcheck: 'false', autocomplete: 'off' });
    el.add.addEventListener('keydown', e => e.key === 'Enter' && add(el.add.value));
    el.pick = h('select', { class: 'in', 'aria-label': 'Pick an item from the list' });
    el.pick.addEventListener('change', () => { const n = el.pick.value; el.pick.value = ''; add(n); });
    el.preset = h('select', { class: 'in', 'aria-label': 'Load a preset list' });
    el.preset.addEventListener('change', () => { const n = el.preset.value; el.preset.value = ''; usePreset(n); });
    el.list = h('div', { class: 'shop-rows' });
    el.num = h('span', { class: 'n' });
    el.count = h('span', { class: 'meta' }, el.num, ' chosen');

    const merchants = card({ title: 'Merchants', cls: 'shop-mc' },
      toggle('merchant_on', 'Merchant detection', 'Tells you when a merchant shows up'),
      row('Auto merchant collection', 'Teleports to merchants and buys the items below',
        sub(h('span', { text: 'Teleport to' }), chips('collect_merchants', { label: 'Teleport to' })),
        switchEl('collect_on', 'Auto merchant collection')),
      h('div', { class: 'shop-list' },
        h('h3', { class: 'h' }, 'Items to buy', el.count),
        h('p', { class: 'hp shop-hint', text: 'Each merchant buys only its own list. Leave Amount empty to buy all they have' }),
        h('div', { class: 'shop-tabs' }, tabs()),
        h('div', { class: 'shop-add' }, el.add, el.pick, el.preset, button('Add', () => add(el.add.value))),
        el.head = h('div', { class: 'shop-head', 'aria-hidden': 'true' }, h('span'), h('span', { text: 'Amount' }), h('span')),
        el.list));

    const eden = switchEl('eden_on', 'Eden detector');
    eden.addEventListener('change', e => {      // capture runs first: never ask the app, which would pop its own box
      if (!eden.checked || !S.settings.fish_on) return;
      e.stopImmediatePropagation();
      eden.checked = false;
      toast("Fishing and Eden can't run together. Turn off Auto fishing first.", 'bad', 5000);
    }, { capture: true });

    const edenCard = card({ title: 'Eden' },
      row('Eden detector', 'Pings your webhook when Eden shows up', eden),
      row('Walk to Eden', 'Set Contract only if its click misses',
        button('Set Contract', () => calibrator('contract')), switchEl('eden_path', 'Walk to Eden')),
      toggle('eden_record', 'Record Eden', 'Saves a 60 second clip of Eden'),
      row('Leave limbo in', 'Resets to main world to roll in these biomes, Goes back to limbo after biome ends.',
        sub(chips('eden_leave', { label: 'Leave limbo in' }))),
      row('Discord user to ping', 'Discord user id pinged for Eden',
        text('eden_ping', { width: 180, mono: true, placeholder: 'User ID', label: 'Discord user id pinged for Eden' })));

    root.append(merchants, edenCard);
    draw();
  },

  tick(s) {
    if (JSON.stringify(s.settings.buy_items || {}) !== el.json) draw();
  },
};
