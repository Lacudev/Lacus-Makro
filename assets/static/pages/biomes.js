// Stats: run stats for a picked view and every biome seen while Lacus Makro ran.
import { h, card, api, toast, enter, swap, animate, animateNumber, roll, enterList, dot, S } from '../app.js';

const el = {};
let shape = '';
let shownAt = '';

const today = () => {
  const d = new Date();
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`;
};
const whole = n => Math.round(n).toLocaleString('en-US');

function value(node, v) {        // the app formats every number; tick the plain ones, roll the clock
  v = String(v);
  if (/^\d{1,3}(,\d{3})*$/.test(v)) return animateNumber(node, +v.replace(/,/g, ''), { format: whole });
  if (/^\d+\.\d$/.test(v)) return animateNumber(node, +v, { format: n => n.toFixed(1) });
  node._n = 0;
  if (/^\d+h \d\dm$/.test(v)) roll(node, v.replace(' ', ' ')); else node.textContent = v;
}

function rise(node, i, base = 0) {
  animate(node, [{ opacity: 0, transform: 'translateY(8px)' }, { opacity: 1, transform: 'none' }],
    { duration: 320, delay: base + i * 45, fill: 'backwards' });
  return node;
}

function build(d) {
  el.vals = [];
  if (d.empty) return [h('p', { class: 'empty', text: 'Press Start to begin a run.' })];
  const num = row => {
    const n = h('span', { class: 'n' });
    n._n = 0;                     // first numbers tick up from 0
    el.vals.push([n, row]);
    return n;
  };
  const tiles = d.tiles.map(([name], i) => {
    const t = h('div', { class: 'st-tile' });
    t.append(h('div', { class: 'st-v' }, num(null)), h('div', { class: 'st-k', text: name }));
    return rise(t, i);
  });
  const sections = d.sections.map(([title, rows, wide], i) => rise(h('section', { class: 'st-sec' + (wide ? ' wide' : '') },
    h('h3', { text: title }),
    h('div', { class: 'st-rows' }, rows.map(([name]) => {
      const r = h('div', { class: 'st-row' }, h('span', { text: name }));
      r.append(num(r));
      return r;
    }))), i, 140));
  return [h('div', { class: 'st-tiles' }, tiles), h('div', { class: 'st-secs' }, sections)];
}

function fill(d) {
  const vals = [...d.tiles.map(t => t[1]), ...d.sections.flatMap(s => s[1].map(r => r[1]))];
  el.vals.forEach(([node, row], i) => {
    value(node, vals[i]);
    row?.classList.toggle('zero', vals[i] === '0' || vals[i] === '');
  });
}

function showStats(d) {
  for (const b of el.views) b.setAttribute('aria-pressed', String(b.dataset.v === d.view));
  const custom = d.view === 'Custom';
  if (el.dates.hidden === custom) {
    el.dates.hidden = !custom;
    if (custom) enter(el.dates, 4);
  }
  if (custom && !el.dates.contains(document.activeElement)) { el.from.value = d.from; el.to.value = d.to; }
  el.label.textContent = d.label;
  const at = d.view + (custom ? d.from + d.to : '');
  const key = JSON.stringify([at, d.empty, d.tiles.map(t => t[0]), d.sections.map(s => [s[0], s[1].map(r => r[0])])]);
  if (key === shape) return fill(d);
  const moved = shape && at !== shownAt;
  shape = key;
  shownAt = at;
  const go = () => { el.body.replaceChildren(...build(d)); fill(d); };
  moved ? swap(el.body, go) : go();
}

async function pick(view) {
  const args = { view };
  if (view === 'Custom') {
    args.from = el.from.value || today();
    args.to = el.to.value || today();
  }
  try { showStats(await api.do('stats_view', args)); } catch (e) { toast(e.message, 'bad', 5000); }
}

function biomeRow(b) {
  const bar = h('span', { class: 'bm-fill', style: `background:${b.colour}` });
  const n = h('span', { class: 'n bm-n' });
  n._n = 0;
  const r = h('div', { class: 'bm-row' }, h('span', { class: 'bm-name', text: b.name }), h('span', { class: 'bm-track' }, bar), n);
  r._bar = bar;
  r._count = n;
  return r;
}

function showBiomes(c) {
  animateNumber(el.total, c.total, { format: whole });
  enterList(el.seen, c.seen.length ? c.seen : [null], b => b ? b.name : '', b => b
    ? biomeRow(b) : h('p', { class: 'empty', text: 'Nothing yet: biomes are counted while Lacus Makro runs' }));
  [...el.seen.children].forEach((r, i) => {
    const b = c.seen[i];
    if (!b) return;
    animateNumber(r._count, b.n, { format: whole });
    const to = `scaleX(${Math.max(b.f, 0.015)})`;
    if (r._bar.style.transform === to) return;
    if (!r._bar.style.transform) {           // new bar: grows in from the left
      r._bar.style.transitionDelay = `${Math.min(i, 12) * 30}ms`;
      void r._bar.offsetWidth;
    }
    r._bar.style.transform = to;
  });

  el.unseenCard.hidden = !c.unseen.length;
  enterList(el.unseen, c.unseen, u => u.name, u => h('div', { class: 'bm-un' },
    h('span', { class: 'bm-ring', style: `border-color:${u.colour}` }), h('span', { text: u.name })));

  const least = c.seen.length ? Math.min(...c.seen.map(b => b.n)) : 0;
  const few = c.seen.filter(b => b.n === least);
  el.leastCard.hidden = c.seen.length < 2;
  const key = few.map(b => b.name).join('|') + least;
  if (el.least._key === key) return;
  el.least._key = key;
  el.least.replaceChildren(...few.map(b => h('div', { class: 'bm-least' }, dot(b.colour), h('span', { text: b.name }))),
    h('p', { class: 'hp', text: `${least.toLocaleString('en-US')} time${least === 1 ? '' : 's'}${few.length > 1 ? ' each' : ''}` }));
}

export default {
  render(root) {
    el.views = (S.live.stats?.views || []).map(v =>
      h('button', { class: 'sg', type: 'button', 'aria-pressed': 'false', 'data-v': v, text: v, onclick: () => pick(v) }));
    el.from = h('input', { class: 'in', type: 'date', 'aria-label': 'From' });
    el.to = h('input', { class: 'in', type: 'date', 'aria-label': 'To' });
    const changed = () => el.from.value && el.to.value && pick('Custom');
    el.from.addEventListener('change', changed);
    el.to.addEventListener('change', changed);
    el.dates = h('div', { class: 'st-dates', hidden: true }, h('span', { text: 'From' }), el.from, h('span', { text: 'to' }), el.to);
    el.label = h('div', { class: 'st-label' });
    el.body = h('div', { class: 'st-body' });
    const runs = card({ cls: 'pad' },
      h('div', { class: 'st-head' }, h('h2', { class: 'h', text: 'Runs' }),
        h('div', { class: 'seg', role: 'group', 'aria-label': 'Stats for' }, el.views)),
      el.dates, el.label, el.body);

    el.total = h('span', { class: 'n bm-total' });
    el.seen = h('div');
    const seen = card({ cls: 'pad' }, h('div', { class: 'bm-head' }, h('h2', { class: 'h', text: 'Seen' }), el.total), el.seen);
    el.unseen = h('div');
    el.unseenCard = card({ cls: 'pad' }, h('h2', { class: 'h', text: 'Not seen yet' }), el.unseen);
    el.least = h('div');
    el.leastCard = card({ cls: 'pad' }, h('h2', { class: 'h', text: 'Seen least' }), el.least);
    root.append(runs, h('div', { class: 'bm' }, seen, h('aside', { class: 'bm-side' }, el.unseenCard, el.leastCard)));
  },

  tick(s) {
    if (s.live.stats) showStats(s.live.stats);
    if (s.live.biome_counts) showBiomes(s.live.biome_counts);
  },
};
