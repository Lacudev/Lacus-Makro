// Auto fishing: walking and selling settings, this run's catch on the side.
import { calibrator } from '../calibrate.js';
import { h, card, row, toggle, switchEl, number, button, enter, enterList, animateNumber, toast, modal, api, S, META } from '../app.js';

const el = {};

// The app refuses two at once so say it here instead of sending.
// Listens in the capture phase on any box holding the switch, so the switch's own commit never runs.
export function oneOf(box, other, msg) {
  box.addEventListener('change', e => {
    if (!e.target.matches('.sw') || !e.target.checked || !S.settings[other]) return;
    e.stopPropagation();
    e.target.checked = false;
    toast(msg, 'bad', 5000);
  }, true);
  return box;
}

// Auto-buy at Flarg's shop: {item: amount or ''}, '' = all; the daily items always buy their daily amount
const X = '<svg width="14" height="14" viewBox="0 0 14 14" fill="none" stroke="currentColor" stroke-width="1.5" ' +
  'stroke-linecap="round" aria-hidden="true"><path d="M3.5 3.5l7 7M10.5 3.5l-7 7"/></svg>';
const MOST = 1000000;
const shopList = () => S.settings.fish_shop || {};
const daily = name => META.settings.fish_shop?.presets?.[name];

async function shopSave(next) {
  try { await api.set('fish_shop', next); S.settings.fish_shop = next; } catch (e) { toast(e.message, 'bad', 5000); }
  drawShop();
}

function shopRow(name) {
  const qty = h('input', { class: 'in n', inputmode: 'numeric', placeholder: 'all', 'aria-label': name + ' amount' });
  if (daily(name)) {
    qty.disabled = true;
    qty.title = `${daily(name)} a day`;
  }
  qty.addEventListener('keydown', e => e.key === 'Enter' && qty.blur());
  qty.addEventListener('change', async () => {
    const t = qty.value.replace(/[,\s]/g, '');
    const q = t === '' ? '' : /^\d+$/.test(t) && +t >= 1 && +t <= MOST ? +t : NaN;
    const back = () => { qty.value = shopList()[name] ?? ''; };
    if (Number.isNaN(q)) { back(); toast(`Amount is 1 to ${MOST.toLocaleString()}, or empty for all`, 'bad'); return; }
    if (q > 1000 && !await modal({ title: 'Buy over 1000?',
      text: `${q.toLocaleString()} ${name} is bought in batches of 1000, one after another.`,
      buttons: [['Cancel', false], ['Buy ' + q.toLocaleString(), true]] })) { back(); return; }
    shopSave({ ...shopList(), [name]: q });
  });
  const x = h('button', { class: 'shop-x', type: 'button', 'aria-label': 'Remove ' + name, title: 'Remove' });
  x.innerHTML = X;
  x.addEventListener('click', () => { const next = { ...shopList() }; delete next[name]; shopSave(next); });
  const r = h('div', { class: 'shop-it' }, h('span', { text: name, title: name }), qty, x);
  r._qty = qty;
  return r;
}

// One imported walk: Import .ahk (native file box) and Use built-in. The other walk is never touched.
// No file box (a browser, or it failed): a box to paste the file's path shows instead.
function pathRow(part, label, hint) {
  const now = h('span', { class: 'fish-path dim' });
  const load = async path => {
    const r = await api.do('fishing.import_path', { part, path });
    toast(r.msg + (r.notes?.length ? ` (${r.notes.join(' ')})` : ''), '', 5000);
    showPaths(r.status);
  };
  const typed = h('input', { class: 'in', hidden: true, placeholder: 'Paste the .ahk path, then Enter',
    'aria-label': label + ' file path', style: 'width:240px' });
  typed.addEventListener('keydown', async e => {
    if (e.key !== 'Enter' || !typed.value.trim()) return;
    try { await load(typed.value.trim()); typed.value = ''; typed.hidden = true; }
    catch (err) { toast(err.message, 'bad', 5000); }
  });
  const off = button('Use built-in', async () => showPaths(await api.do('fishing.clear_path', { part })));
  const pick = button('Import .ahk', async () => {
    let path;
    try { path = await window.lacus?.pickAhk(); } catch { path = undefined; }
    if (path === undefined) { typed.hidden = false; typed.focus(); return; }
    if (path) {
      try { await load(path); } catch (err) { toast(err.message, 'bad', 5000); }
    }
  });
  el['path_' + part] = { now, off };
  return row(label, hint, now, typed, pick, off);
}

function showPaths(st) {
  for (const part of ['fish', 'sell']) {
    const p = el['path_' + part];
    const from = st?.loaded && st[part + '_from'];
    p.now.textContent = from || 'Built-in';
    const n = part === 'fish' ? st?.fish_steps : st?.sell_steps;
    p.now.title = from ? `${n} key press${n === 1 ? '' : 'es'}` : '';
    p.off.hidden = !from;
  }
}

function drawShop() {
  const mine = shopList();
  const names = Object.keys(mine);
  const key = names.join('|');
  if (key !== el.shopNames) {
    el.shopNames = key;
    enterList(el.shopRows, names.length ? names : [''], n => n,
      n => n ? shopRow(n) : h('div', { class: 'empty', text: 'Nothing on the list yet' }));
    el.shopPick.replaceChildren(h('option', { value: '', text: 'Add an item' }),
      ...(META.settings.fish_shop?.items || []).filter(n => !(n in mine)).map(n => h('option', { value: n, text: n })));
    el.shopHead.hidden = !names.length;
  }
  for (const r of el.shopRows.children)
    if (r._qty && document.activeElement !== r._qty) r._qty.value = daily(r._key) ?? mine[r._key] ?? '';
  el.shopJson = JSON.stringify(mine);
}

function stat(label, cls = '') {
  const dd = h('dd', { class: 'n ' + cls, text: '0' });
  return [h('div', {}, h('dt', { text: label }), dd), dd];
}

export default {
  render(root, head) {
    head.append(oneOf(h('label', { class: 'fish-on' }, 'On', switchEl('fish_on', 'Auto fishing')), 'eden_on',
      "Fishing and Eden can't run together. Turn off Eden detector first."));

    el.eden = h('p', { class: 'fish-note', hidden: true,
      text: 'The Eden detector is on, so fishing stays off. Turn it off in Merchants and Eden first.' });

    el.sellEvery = number('fish_sell', { width: 72, label: 'Sell every' });
    el.sellAmount = number('fish_sell_amount', { width: 72, label: 'Sell amount' });

    const walking = card({ title: 'Walking' },
      row('Fishing buttons', 'Only needed if a click misses the bar or the shop', button('Calibrate', () => calibrator())));

    const selling = card({ title: 'Selling' },
      toggle('fish_full_check', 'Full bag check', 'Sells when the game says your bag is full'),
      el.everyRow = row('Sell every', 'Fish caught before selling and 0 turns it off (off with Full bag check)', el.sellEvery),
      toggle('fish_sell_all', 'Sell all', 'Sells every fish in your bag'),
      el.amountRow = row('Sell amount', 'Kinds of fish sold when Sell all is off', el.sellAmount));

    el.shopRows = h('div', { class: 'shop-rows' });
    el.shopPick = h('select', { class: 'in', 'aria-label': 'Add an item to buy' });
    el.shopPick.addEventListener('change', () => {
      const n = el.shopPick.value;
      el.shopPick.value = '';
      if (n) shopSave({ ...shopList(), [n]: '' });
    });
    el.shopHead = h('div', { class: 'shop-head', 'aria-hidden': 'true' }, h('span'), h('span', { text: 'Amount' }), h('span'));
    const shop = card({ title: 'Fishing shop' },
      toggle('fish_shop_on', 'Auto buy', 'Buys the items below from Flarg once per restock'),
      h('p', { class: 'hp shop-hint', text: 'Leave Amount empty to buy all there are. Heavenly Potion, Warp Potion and Potion of Bound buy their daily amount' }),
      el.shopPick, el.shopHead, el.shopRows);

    const [caught, c] = stat('Fish caught', 'big');
    const [perH, p] = stat('Per hour', 'big');
    const [points, pt] = stat('Fish points gained', 'big');
    const [sells, s] = stat('Sells');
    const [lost, l] = stat('Fish lost');
    Object.assign(el, { c, p, pt, s, l });
    el.empty = h('p', { class: 'empty', text: 'Numbers show up here once a run starts' });
    el.stats = h('dl', { class: 'fish-stats' }, caught, perH, points, h('div', { class: 'fish-pair' }, sells, lost));
    el.runMeta = h('span', { class: 'meta' });
    const run = card({ cls: 'pad fish-run', open: true },
      h('h2', { class: 'h', style: 'margin:0 0 16px' }, 'This run', el.runMeta), el.empty, el.stats);

    const paths = card({ title: 'Walk paths' },
      h('p', { class: 'hp', text: 'Your own walks from AutoHotkey scripts, one file each. Without one, Lacus Makro walks its own way. Used from the next Start' }),
      pathRow('fish', 'Fish path', 'Spawn to the fishing spot'),
      pathRow('sell', 'Sell path', 'Spawn to the shop. Put ; SELL where it sells, then the walk back to the spot (or it uses the fish path)'));
    api.do('fishing.paths').then(showPaths).catch(() => {});
    el.cards = h('div', { class: 'fish-main' }, el.eden, walking, selling, shop, paths);
    root.append(h('div', { class: 'fish' }, el.cards, run));
    drawShop();
  },

  tick(s) {
    const st = s.settings;
    if (JSON.stringify(st.fish_shop || {}) !== el.shopJson) drawShop();
    el.sellEvery.disabled = !!st.fish_full_check;
    el.sellAmount.disabled = !!st.fish_sell_all;
    el.everyRow.classList.toggle('locked', !!st.fish_full_check);
    el.amountRow.classList.toggle('locked', !!st.fish_sell_all);
    el.cards.classList.toggle('off', !st.fish_on);
    const eden = !!st.eden_on && !st.fish_on;
    if (el.eden.hidden === eden) { el.eden.hidden = !eden; if (eden) enter(el.eden, -4); }

    const f = s.live.fishing;
    el.empty.hidden = !!f;
    el.stats.hidden = !f;
    el.runMeta.textContent = f ? (f.running ? 'Running' : 'Last run') : '';
    if (!f) return;
    animateNumber(el.c, f.caught);
    animateNumber(el.p, f.per_h, { format: n => n.toFixed(1) });
    if (f.reading) { el.pt._n = undefined; el.pt.textContent = 'Reading'; }
    else animateNumber(el.pt, f.points, { format: n => (n > 0 ? '+' : '') + Math.round(n).toLocaleString() });
    animateNumber(el.s, f.sells);
    animateNumber(el.l, f.lost);
  },
};
