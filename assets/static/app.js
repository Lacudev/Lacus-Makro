// Lacus Makro web UI shell: nav, state polling, control builders bound to settings keys, motion helpers.
// Pages live in pages/<key>.js and export default { render(el, head), tick(S) }.

import { mood } from './fx.js';

const TOKEN = new URLSearchParams(location.search).get('t') || '';
const still = matchMedia('(prefers-reduced-motion: reduce)');
export const quiet = () => still.matches || S.settings.ui_motion === false;      // Animations switched off here or in Windows
export const EASE = 'cubic-bezier(.22, 1, .36, 1)';
export let S = { settings: {}, live: {} };      // latest /api/state
export let META = { settings: {}, pages: [] };  // /api/meta: kinds, choices, pages
const listeners = new Set();

// ------------------------------------------------------------------ api
async function call(method, path, body) {
  const r = await fetch(path, { method, headers: { 'X-Token': TOKEN, 'Content-Type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body) });
  const j = await r.json().catch(() => ({}));
  if (!r.ok) throw new Error(j.error || 'HTTP ' + r.status);
  return j;
}

export const api = {
  state: page => call('GET', page === undefined ? '/api/state' : '/api/state?page=' + encodeURIComponent(page)),
  meta: () => call('GET', '/api/meta'),
  async set(key, value) {
    const j = await call('POST', '/api/set', { key, value });
    S.settings[key] = j.value;
    refresh(key);
    setTimeout(poll, 150);       // traces may have changed other settings
    return j.value;
  },
  async do(action, args = {}) {
    const j = await call('POST', '/api/do', { action, args });
    setTimeout(poll, 150);
    return j.result;
  },
};

export function onState(fn) { listeners.add(fn); return () => listeners.delete(fn); }

// ------------------------------------------------------------------ dom
export function h(tag, props = {}, ...kids) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(props || {})) {
    if (v === null || v === undefined || v === false) continue;
    if (k === 'class') el.className = v;
    else if (k === 'text') el.textContent = v;
    else if (k === 'style') el.style.cssText = v;
    else if (k.startsWith('on')) el.addEventListener(k.slice(2), v);
    else el.setAttribute(k, v === true ? '' : v);
  }
  for (const kid of kids.flat(Infinity)) if (kid !== null && kid !== undefined && kid !== false)
    el.append(kid instanceof Node ? kid : document.createTextNode(String(kid)));
  return el;
}

// ------------------------------------------------------------------ motion (transform and opacity only)
export function animate(el, frames, opts = {}) {
  if (quiet() || !el.animate) return null;
  return el.animate(frames, { duration: 180, easing: EASE, ...opts });
}

export function enter(el, dy = 6) {      // fade and slide in once
  animate(el, [{ opacity: 0, transform: `translateY(${dy}px)` }, { opacity: 1, transform: 'none' }]);
  return el;
}

export function swap(el, change) {      // cross-fade: out, change(), back in
  const out = animate(el, [{ opacity: 1, transform: 'none' }, { opacity: 0, transform: 'translateY(-3px)' }],
    { duration: 110, easing: 'ease-in' });
  const go = () => { change(); enter(el, 3); };
  if (out) out.onfinish = go; else change();
}

export function animateNumber(el, to, { format = n => Math.round(n).toLocaleString(), ms = 500 } = {}) {
  const from = el._n ?? to;
  el._n = to;
  cancelAnimationFrame(el._raf);
  if (from === to || quiet() || typeof to !== 'number') { el.textContent = typeof to === 'number' ? format(to) : to; return; }
  const t0 = performance.now();
  const step = now => {
    const k = Math.min(1, (now - t0) / ms), e = 1 - Math.pow(1 - k, 3);
    el.textContent = format(from + (to - from) * e);
    if (k < 1) el._raf = requestAnimationFrame(step);
  };
  el._raf = requestAnimationFrame(step);
}

export function roll(el, text) {        // changed characters roll up, like a clock
  text = String(text);
  el.classList.add('roll');
  const old = [...el.children];
  if (old.length !== text.length) {
    el.replaceChildren(...[...text].map(c => h('span', { text: c })));
    return;
  }
  [...text].forEach((c, i) => {
    if (old[i].textContent === c) return;
    old[i].textContent = c;
    animate(old[i], [{ transform: 'translateY(70%)', opacity: 0 }, { transform: 'none', opacity: 1 }], { duration: 220 });
  });
}

export function enterList(el, items, keyOf, make) {   // keyed rows; new ones slide in from the top
  const had = new Map([...el.children].map(c => [c._key, c]));
  const first = !el._filled;
  el._filled = true;
  const rows = items.map(it => {
    const k = keyOf(it);
    let row = had.get(k);
    if (!row) {
      row = make(it);
      row._key = k;
      row._new = !first;
    }
    return row;
  });
  if (rows.length !== el.children.length || rows.some((r, i) => r !== el.children[i]))
    el.replaceChildren(...rows);          // same rows in the same order: leave them, no relayout, focus kept
  for (const row of rows) if (row._new) {
    row._new = false;
    animate(row, [{ opacity: 0, transform: 'translateY(-8px)' }, { opacity: 1, transform: 'none' }], { duration: 260 });
  }
}

// ------------------------------------------------------------------ toasts
export function toast(text, kind = '', ms = 3000) {
  const box = document.getElementById('toasts');
  const t = h('div', { class: 'toast ' + kind, role: kind === 'bad' ? 'alert' : 'status' },
    h('span', { class: 'dt' }), h('span', { text }), h('button', { 'aria-label': 'Close', text: '×', onclick: () => gone() }));
  let done = false;
  const gone = () => {
    if (done) return;
    done = true;
    const a = animate(t, [{ opacity: 1, transform: 'none' }, { opacity: 0, transform: 'translateY(8px)' }], { duration: 160 });
    if (a) a.onfinish = () => t.remove(); else t.remove();
  };
  box.append(t);
  animate(t, [{ opacity: 0, transform: 'translateY(10px)' }, { opacity: 1, transform: 'none' }], { duration: 220 });
  setTimeout(gone, Math.max(2500, Math.min(ms, 15000)));
  while (box.children.length > 4) box.firstChild.remove();
  return t;
}

// ------------------------------------------------------------------ modal
// Resolves with the picked button's value (the typed text for a field's OK, null for Cancel);
// Escape gives `safe`. The promise's close(v) shuts it from outside.
export function modal({ title = '', text = '', buttons = [['OK', true]], safe = null, field = null } = {}) {
  let close;
  const p = new Promise(done => {
    const shell = document.querySelector('.shell');
    const input = field ? h('input', { class: 'in', type: field.secret ? 'password' : 'text', spellcheck: 'false',
      autocomplete: 'off', 'aria-label': title || 'Answer', style: 'width:100%;text-align:left' }) : null;
    if (input) input.value = field.value || '';
    const btns = buttons.map(([label, v]) => h('button', { class: 'b2', type: 'button', text: label, onclick: () => close(v) }));
    const box = h('div', { class: 'modal', role: 'dialog', 'aria-modal': 'true', 'aria-label': title || 'Lacus Makro' },
      title ? h('h2', { class: 'h', text: title }) : null, text ? h('p', { text }) : null, input, h('div', { class: 'btns' }, btns));
    const back = h('div', { class: 'scrim' }, box);
    const key = e => {
      if (e.key === 'Escape') { e.preventDefault(); close(safe); }
      else if (e.key === 'Enter' && input && document.activeElement === input) { e.preventDefault(); close(true); }
    };
    let over = false;
    close = v => {
      if (over) return;
      over = true;
      removeEventListener('keydown', key, true);
      if (shell) shell.inert = false;
      animate(back, [{ opacity: 1 }, { opacity: 0 }], { duration: 140, easing: 'ease-in' });
      const a = animate(box, [{ opacity: 1, transform: 'none' }, { opacity: 0, transform: 'translateY(6px) scale(.98)' }],
        { duration: 140, easing: 'ease-in' });
      if (a) a.onfinish = () => back.remove(); else back.remove();
      done(input && v === true ? input.value : v);
    };
    addEventListener('keydown', key, true);
    if (shell) shell.inert = true;
    document.body.append(back);
    animate(back, [{ opacity: 0 }, { opacity: 1 }], { duration: 180 });
    animate(box, [{ opacity: 0, transform: 'translateY(8px) scale(.98)' }, { opacity: 1, transform: 'none' }], { duration: 220 });
    (input || btns[buttons.findIndex(b => b[1] === safe)] || btns[btns.length - 1])?.focus();
  });
  p.close = v => close(v);
  return p;
}

// ------------------------------------------------------------------ controls bound to settings
const binds = new Set();

function bind(key, el, show) {
  if (!(key in META.settings)) console.warn('unknown setting', key);
  const b = { key, el, show, busy: false };
  binds.add(b);
  if (key in S.settings) show(S.settings[key]);
  return b;
}

function refresh(only) {
  for (const b of binds) {
    if (only && b.key !== only) continue;
    if (b.busy || b.el.contains(document.activeElement) && b.el.matches('input:not([type=checkbox]), select, textarea')) continue;
    b.show(S.settings[b.key]);
  }
}

export async function commit(b, value) {
  b.busy = true;
  try {
    const v = await api.set(b.key, value);
    b.busy = false;
    b.show(v);
  } catch (e) {
    b.busy = false;
    toast(e.message[0].toUpperCase() + e.message.slice(1), 'bad', 5000);
    b.show(S.settings[b.key]);
  }
}

export function switchEl(key, label) {
  const el = h('input', { class: 'sw', type: 'checkbox', 'aria-label': label });
  const b = bind(key, el, v => { el.checked = !!v; });
  el.addEventListener('change', () => commit(b, el.checked));
  return el;
}

export function number(key, { width = 88, placeholder, label } = {}) {
  const m = META.settings[key] || {};
  const el = h('input', { class: 'in n', inputmode: m.kind === 'float' ? 'decimal' : 'numeric', placeholder,
    'aria-label': label, style: `width:${width}px` });
  const b = bind(key, el, v => { el.value = v ?? ''; });
  el.addEventListener('change', () => {
    const v = m.kind === 'float' ? parseFloat(el.value) : parseInt(el.value.replace(/[,\s]/g, ''), 10);
    if (Number.isNaN(v)) { b.show(S.settings[key]); return; }
    commit(b, v);
  });
  el.addEventListener('keydown', e => e.key === 'Enter' && el.blur());
  return el;
}

export function text(key, { width, placeholder, secret = false, mono = false, label } = {}) {
  const el = h('input', { class: 'in' + (mono ? ' n' : ''), type: secret ? 'password' : 'text', placeholder,
    spellcheck: 'false', autocomplete: 'off', 'aria-label': label, style: width ? `width:${width}px;text-align:left` : 'width:100%;text-align:left' });
  const b = bind(key, el, v => { el.value = v ?? ''; });
  el.addEventListener('change', () => commit(b, el.value));
  el.addEventListener('keydown', e => e.key === 'Enter' && el.blur());
  return el;
}

export function select(key, { label } = {}) {
  const el = h('select', { class: 'in', 'aria-label': label },
    (META.settings[key]?.choices || []).map(([v, l]) => h('option', { value: v, text: l })));
  const b = bind(key, el, v => { el.value = v; });
  el.addEventListener('change', () => commit(b, el.value));
  return el;
}

export function chips(key, { label } = {}) {   // pick any of a setting's choices
  const el = h('div', { class: 'chips', role: 'group', 'aria-label': label });
  const btns = (META.settings[key]?.choices || []).map(([v, l]) =>
    h('button', { class: 'ch', type: 'button', 'aria-pressed': 'false', text: l, 'data-v': v }));
  el.append(...btns);
  const b = bind(key, el, v => btns.forEach(x => x.setAttribute('aria-pressed', String((v || []).includes(x.dataset.v)))));
  el.addEventListener('click', e => {
    const x = e.target.closest('.ch');
    if (!x) return;
    const now = new Set(S.settings[key] || []);
    now.has(x.dataset.v) ? now.delete(x.dataset.v) : now.add(x.dataset.v);
    commit(b, btns.map(y => y.dataset.v).filter(v => now.has(v)));
  });
  return el;
}

export function when(key, ...kids) {     // shown only while a bool setting is on
  const el = h('div', { class: 'when-on' }, ...kids);
  let was;
  bind(key, el, v => {
    el.hidden = !v;
    if (v && was === false) enter(el, 4);
    was = !!v;
  });
  return el;
}

// ------------------------------------------------------------------ menus
// Every plain <select> opens this list instead of the OS one. The select stays the value and fires 'change',
// so pages build raw selects as before. ponytail: delegated listeners on window, no per-select upgrade needed.
let menu = null;
const hues = {};                 // biome colour by squashed name or value, for the dots
const squash = s => String(s).toUpperCase().replace(/[^A-Z0-9]/g, '');
const plain = el => el?.tagName === 'SELECT' && !el.disabled && !el.multiple && el.size <= 1;

function openMenu(sel) {
  closeMenu();
  const opts = [...sel.options].filter(o => !o.hidden && o.value !== '');   // '' is a page's placeholder
  const items = opts.map((o, i) => {
    const hue = hues[squash(o.value)] || hues[squash(o.text)];
    return h('div', { class: 'mi', role: 'option', id: 'mi-' + i, 'aria-selected': String(o.selected),
      'aria-disabled': o.disabled ? 'true' : null }, hue ? dot(hue) : null, h('span', { text: o.text }));
  });
  if (!items.length) items.push(h('div', { class: 'mi', role: 'option', id: 'mi-0', 'aria-disabled': 'true' }, h('span', { text: 'Nothing to pick' })));
  const el = h('div', { class: 'menu', role: 'listbox', id: 'menu', 'aria-label': sel.getAttribute('aria-label') || null }, items);
  menu = { sel, el, opts, items, i: -1, q: '' };
  const r = sel.getBoundingClientRect();
  el.style.minWidth = r.width + 'px';
  document.body.append(el);
  const below = innerHeight - r.bottom - 12, above = r.top - 12;
  const up = el.offsetHeight > below && above > below;
  el.style.maxHeight = Math.min(300, up ? above : below) + 'px';
  el.style.left = Math.max(8, Math.min(r.left, innerWidth - el.offsetWidth - 8)) + 'px';
  if (up) el.style.bottom = innerHeight - r.top + 4 + 'px'; else el.style.top = r.bottom + 4 + 'px';
  el.style.transformOrigin = up ? 'bottom left' : 'top left';
  el.addEventListener('mousedown', e => e.preventDefault());     // the select keeps focus
  el.addEventListener('pointermove', e => { const x = e.target.closest('.mi'); if (x) active(items.indexOf(x), false); });
  el.addEventListener('click', e => { const x = e.target.closest('.mi'); if (x) pick(items.indexOf(x)); });
  sel.setAttribute('aria-expanded', 'true');
  sel.setAttribute('aria-controls', 'menu');
  active(Math.max(0, opts.findIndex(o => o.selected)));
  animate(el, [{ opacity: 0, transform: `translateY(${up ? 4 : -4}px) scale(.97)` }, { opacity: 1, transform: 'none' }], { duration: 140 });
}

function closeMenu() {
  if (!menu) return;
  const { sel, el } = menu;
  menu = null;
  sel.setAttribute('aria-expanded', 'false');
  sel.removeAttribute('aria-activedescendant');
  el.style.pointerEvents = 'none';
  const a = animate(el, [{ opacity: 1 }, { opacity: 0 }], { duration: 90, easing: 'ease-in' });
  if (a) a.onfinish = () => el.remove(); else el.remove();
}

function active(i, scroll = true) {
  if (!menu || i < 0 || i === menu.i) return;
  menu.items[menu.i]?.classList.remove('on');
  menu.i = i;
  menu.items[i].classList.add('on');
  menu.sel.setAttribute('aria-activedescendant', 'mi-' + i);
  if (scroll) menu.items[i].scrollIntoView({ block: 'nearest' });
}

function step(from, by) {        // next pickable option from `from`, stopping at the ends
  const { opts } = menu;
  for (let j = from + by; j >= 0 && j < opts.length; j += by) if (!opts[j].disabled) return j;
  return -1;
}

function pick(i) {
  const { sel, opts } = menu, o = opts[i];
  if (!o || o.disabled) return;
  closeMenu();
  if (o.selected || !sel.isConnected) return;
  o.selected = true;
  sel.dispatchEvent(new Event('input', { bubbles: true }));
  sel.dispatchEvent(new Event('change', { bubbles: true }));
}

function jump(ch) {              // type-to-jump: letters typed close together build one search
  clearTimeout(jump.t);
  jump.t = setTimeout(() => { if (menu) menu.q = ''; }, 600);
  const q = menu.q += ch.toLowerCase(), n = menu.opts.length;
  const from = q.length === 1 ? menu.i + 1 : menu.i;
  for (let k = 0; k < n; k++) {
    const j = (from + k + n) % n, o = menu.opts[j];
    if (!o.disabled && o.text.toLowerCase().startsWith(q)) return active(j);
  }
}

function menuKey(e) {
  const k = e.key, typed = k.length === 1 && !e.ctrlKey && !e.altKey && !e.metaKey;
  if (k === 'Tab') { closeMenu(); return; }
  e.preventDefault();             // the closed select would change its value on these
  e.stopPropagation();
  if (k === 'Escape' || k === 'Alt' || e.altKey && k === 'ArrowUp') closeMenu();
  else if (k === 'ArrowDown') active(step(menu.i, 1));
  else if (k === 'ArrowUp') active(step(menu.i, -1));
  else if (k === 'Home') active(step(-1, 1));
  else if (k === 'End') active(step(menu.opts.length, -1));
  else if (k === 'PageDown') active(step(Math.min(menu.i + 8, menu.opts.length), -1));
  else if (k === 'PageUp') active(step(Math.max(menu.i - 8, -1), 1));
  else if (k === 'Enter' || k === ' ' && !menu.q) pick(menu.i);
  else if (typed) jump(k);
}

addEventListener('mousedown', e => {
  const sel = e.target.closest?.('select');
  if (menu && !menu.el.contains(e.target)) {
    const same = menu.sel === sel;
    closeMenu();
    if (same) { e.preventDefault(); return; }
  }
  if (!plain(sel) || e.button !== 0) return;
  e.preventDefault();             // no OS list
  sel.focus({ focusVisible: false });
  openMenu(sel);
}, true);

addEventListener('keydown', e => {
  if (menu && e.target === menu.sel) return menuKey(e);
  if (!plain(e.target) || e.ctrlKey || e.metaKey) return;
  const k = e.key, typed = k.length === 1 && !e.altKey;
  if (!(typed || ['ArrowDown', 'ArrowUp', 'Enter', 'F4'].includes(k))) return;
  e.preventDefault();
  openMenu(e.target);
  if (menu && typed && k !== ' ') jump(k);
}, true);

addEventListener('scroll', e => { if (menu && !menu.el.contains(e.target)) closeMenu(); }, true);
addEventListener('resize', closeMenu);
addEventListener('blur', closeMenu);

// ------------------------------------------------------------------ layout pieces
export function card({ title, meta, cls = '', open } = {}, ...kids) {      // one with a heading folds out like a menu
  kids = kids.flat(Infinity).filter(k => k !== null && k !== undefined && k !== false);
  let head = title ? h('h2', { class: 'h' }, title, meta ? h('span', { class: 'meta' }, meta) : null) : null;
  if (!head && kids[0] instanceof Element && kids[0].matches('h2.h')) head = kids.shift();
  const el = h('section', { class: 'cd ' + cls });
  if (head) foldable(el, head, kids, rendering, open); else el.append(...kids);
  return el;
}

// ------------------------------------------------------------------ sections that fold out
let rendering = '';                 // the page being built
let open = null;                    // {page/section: open}, kept in the settings
const folds = [];
const ARROW = 'M4 6l4 4 4-4';

function openMap() { return open ||= { ...(S.settings.ui_open || {}) }; }
function keepOpen(id, v) {
  openMap()[id] = v;
  clearTimeout(keepOpen.t);
  keepOpen.t = setTimeout(() => api.set('ui_open', openMap()).catch(() => { /* only a look */ }), 400);
}

function foldable(el, head, kids, page, shown) {
  const id = page + '/' + [...head.childNodes].filter(n => n.nodeType === 3).map(n => n.data).join('').trim().toLowerCase().replace(/[^a-z0-9]+/g, '-').slice(0, 50);
  const first = shown || ['dashboard', 'biomes'].includes(page) || !folds.some(f => f.page === page);
  const body = h('div', { class: 'fold-in' }, kids);
  const box = h('div', { class: 'fold-box', id: 'fold-' + folds.length }, body);
  const count = head.querySelector('.meta') ? null : h('span', { class: 'fold-n n' });
  const b = h('button', { class: 'fold-b', type: 'button', 'aria-controls': box.id }, h('span', { class: 'fold-t' }, [...head.childNodes]), count, svg(ARROW));
  const set = v => {
    el.classList.toggle('open', v);
    b.setAttribute('aria-expanded', String(v));
    box.inert = !v;
  };
  b.addEventListener('click', () => { const v = !el.classList.contains('open'); set(v); keepOpen(id, v); });
  head.replaceChildren(b);
  el.classList.add('fold');
  el.append(head, box);
  set(openMap()[id] ?? first);
  folds.push({ page, body, count: count || h('span') });
}

function countFolds() {             // "2 / 5" switches on, so a shut section still says what it does
  for (const f of folds) {
    if (f.page !== current) continue;
    const all = [...f.body.querySelectorAll('.sw')].filter(s => !s.closest('[hidden]'));
    const text = all.length ? `${all.filter(s => s.checked).length} / ${all.length} on` : '';
    if (f.count.textContent !== text) f.count.textContent = text;
  }
}

export function sub(...kids) { return h('div', { class: 'sub' }, ...kids); }

export function row(label, hint, ...controls) {   // sub(...) controls go under the hint, the rest on the right
  const below = controls.filter(c => c?.classList?.contains('sub'));
  const right = controls.filter(c => !below.includes(c));
  return h('div', { class: 'rw' + (below.length ? ' top' : '') },
    h('div', { class: 't' }, h('span', { text: label }), hint ? h('span', { class: 'hp', text: hint }) : null, below), right);
}

export function toggle(key, label, hint, ...extra) {
  return row(label, hint, ...extra, switchEl(key, label));
}

export function button(label, act, { args = {}, kind = 'b2', title } = {}) {
  const el = h('button', { class: kind, type: 'button', title }, label);
  el.addEventListener('click', async () => {
    el.disabled = true;
    try { typeof act === 'function' ? await act() : await api.do(act, args); }
    catch (e) { toast(e.message, 'bad', 5000); }
    finally { el.disabled = false; }
  });
  return el;
}

export function buttons(...btns) { return h('div', { class: 'btns' }, ...btns); }
export function kbd(k) { return h('kbd', { class: 'kc', text: k }); }
export function dot(colour) { return h('span', { class: 'dt', style: `background:${colour}` }); }

export function runButton() {   // Start / Stop with its key, quiet pulse while running
  const el = h('button', { class: 'b1', type: 'button' });
  let state = '';
  const show = () => {
    const now = S.live.stopping ? 'stopping' : S.live.running ? 'running' : 'idle';
    if (now === state) return;
    state = now;
    el.classList.toggle('on', now !== 'idle');
    el.disabled = now === 'stopping';
    el.replaceChildren(...(now === 'idle' ? ['Start', kbd('F1')]
      : now === 'running' ? [h('span', { class: 'pulse', 'aria-hidden': 'true' }), 'Stop', kbd('F2')] : ['Stopping…']));
  };
  el.addEventListener('click', async () => {
    try {
      await api.do(S.live.running ? 'stop' : 'start');
    } catch (e) { toast(e.message, 'bad', 5000); }
  });
  onState(show);
  show();
  return el;
}

export function clock(s) {
  s = Math.max(0, s | 0);
  return `${Math.floor(s / 3600)}:${String(Math.floor(s / 60) % 60).padStart(2, '0')}:${String(s % 60).padStart(2, '0')}`;
}

// ------------------------------------------------------------------ pages and nav
const ICONS = {
  dashboard: 'M2.5 2.5h4.5v5h-4.5zM9 2.5h4.5v3H9zM9 7.5h4.5v6H9zM2.5 9.5h4.5v4h-4.5z',
  macro: 'M8 2v2M8 12v2M2 8h2M12 8h2M8 5.5a2.5 2.5 0 100 5 2.5 2.5 0 000-5z',
  accounts: 'M6 7.5a2.5 2.5 0 100-5 2.5 2.5 0 000 5zM1.5 13.5c.5-2.5 2.3-4 4.5-4s4 1.5 4.5 4M11 2.8a2.3 2.3 0 010 4.4M12.5 9.6c1 .6 1.8 1.9 2 3.9',
  legacy: 'M8 2a6 6 0 106 6M8 4.5V8l2.5 1.5M14 2v3.5h-3.5',
  fishing: 'M1.5 8c2.5-3.5 7-3.5 9.5 0-2.5 3.5-7 3.5-9.5 0zM11 8l3.5-2.5v5z',
  items: 'M6 1.5h4M6.5 1.5v3.5L3 12.5a1.5 1.5 0 001.4 2h7.2a1.5 1.5 0 001.4-2L9.5 5V1.5',
  merchant: 'M2.5 5.5h11l-1 8h-9zM5.5 5.5a2.5 2.5 0 015 0',
  biomes: 'M2 13.5h12M4 13.5V8M8 13.5V3M12 13.5V6',
  credits: 'M2 8h2.5l2-4.5 3 9 2-4.5H14',
  discord: 'M3 5.5h10v6.5a1 1 0 01-1 1H4a1 1 0 01-1-1zM3 5.5l5 4 5-4',
  report: 'M8 2.5l6 11H2zM8 7v3M8 11.8v.2',
};
const pages = {};
let current = null;

function svg(d) {
  const s = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  s.setAttribute('viewBox', '0 0 16 16');
  s.setAttribute('aria-hidden', 'true');
  s.innerHTML = `<path d="${d}" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>`;
  return s;
}

function movePill() {
  const a = document.querySelector('.nav a[aria-current="page"]');
  const pill = document.getElementById('pill');
  if (!a || a.hidden || !a.closest('.grp-nav').classList.contains('open')) { pill.style.opacity = 0; return; }
  pill.style.opacity = 1;
  const top = a.getBoundingClientRect().top - pill.parentElement.getBoundingClientRect().top + pill.parentElement.scrollTop;
  pill.style.transform = `translateY(${top}px)`;
}

async function show(key) {
  if (!META.pages.some(p => p.key === key) || key === 'legacy' && !S.settings.multi_on) key = 'accounts';
  if (current === key) return;
  current = key;
  if (location.hash !== '#' + key) history.replaceState(null, '', location.search + '#' + key);
  const info = META.pages.find(p => p.key === key);
  document.getElementById('title').textContent = info.title;
  document.getElementById('sub').textContent = info.sub;
  for (const a of document.querySelectorAll('.nav a'))
    a.dataset.key === key ? a.setAttribute('aria-current', 'page') : a.removeAttribute('aria-current');
  const group = document.querySelector(`.nav a[data-key="${key}"]`)?.closest('.grp-nav');
  if (group && !group.classList.contains('open')) group._set(true);
  movePill();
  for (const p of Object.values(pages)) p.el.hidden = true;
  let p = pages[key];
  if (!p) {
    p = pages[key] = { el: h('div', { class: 'page' }), head: h('div', { class: 'head-extra' }), mod: null };
    document.getElementById('pages').append(p.el);
    document.head.append(h('link', { rel: 'stylesheet', href: `pages/${key}.css`, onerror: e => e.target.remove() }));
    try {
      p.mod = (await import(`./pages/${key}.js`)).default;
      rendering = key;
      p.mod.render(p.el, p.head);
    } catch (e) {
      console.error(e);
      p.el.append(card({ title: 'Could not open' }, h('p', { class: 'empty', text: 'This page has a fault: ' + e.message })));
    }
  }
  if (current !== key) return;
  document.getElementById('head-extra').replaceWith(Object.assign(p.head, { id: 'head-extra' }));
  p.el.hidden = false;
  document.getElementById('main').scrollTop = 0;
  p.mod?.tick?.(S);
  countFolds();
  poll();                       // each page gets only its own live data, so fetch it fresh now
}

const GROUPS = [['Overview', ['dashboard', 'biomes']], ['Automation', ['fishing', 'items', 'merchant']],
  ['Setup', ['discord', 'macro', 'accounts', 'legacy']], ['Help', ['report', 'credits']]];

function buildNav() {
  const nav = document.getElementById('nav');
  const placed = new Set(GROUPS.flatMap(g => g[1]));
  const rest = META.pages.map(p => p.key).filter(k => !placed.has(k));
  for (const [name, keys] of rest.length ? [...GROUPS, ['More', rest]] : GROUPS) {
    const links = keys.map(k => META.pages.find(p => p.key === k)).filter(Boolean).map(p => {
      const a = h('a', { href: '#' + p.key, 'data-key': p.key }, svg(ICONS[p.key] || ICONS.dashboard), h('span', { text: p.title }));
      a.addEventListener('click', e => { e.preventDefault(); show(p.key); });
      return a;
    });
    const box = h('div', { class: 'grp-box' }, h('div', {}, links));
    const b = h('button', { class: 'grp-b', type: 'button' }, h('span', { text: name }), svg(ARROW));
    const g = h('div', { class: 'grp-nav' }, b, box);
    g._set = v => {
      g.classList.toggle('open', v);
      b.setAttribute('aria-expanded', String(v));
      box.inert = !v;
      movePill();
    };
    b.addEventListener('click', () => { const v = !g.classList.contains('open'); g._set(v); keepOpen('nav/' + name.toLowerCase(), v); });
    box.addEventListener('transitionend', movePill);
    nav.append(g);
    g._set(openMap()['nav/' + name.toLowerCase()] ?? name !== 'Help');
  }
}

// ------------------------------------------------------------------ polling
let lastNotice = null;

async function poll() {
  clearTimeout(poll.t);
  if (poll.busy) { poll.again = true; return; }         // one request at a time; re-run once it lands
  poll.busy = true;
  const page = document.hidden ? '' : current || '';            // minimized: only what the shell needs
  try {
    const got = await api.state(page);
    if (page !== (document.hidden ? '' : current || '')) poll.again = true;     // the page changed meanwhile
    else {
      got.live = { ...S.live, ...got.live };              // other pages' last data stays until they are shown again
      S = got;
      const legacy = document.querySelector('.nav a[data-key="legacy"]');      // only while the old manager is on
      if (legacy && legacy.hidden === !!S.settings.multi_on) {
        legacy.hidden = !S.settings.multi_on;
        movePill();
        if (!S.settings.multi_on && current === 'legacy') show('accounts');
      }
      document.getElementById('version').textContent = S.live.version || '';
      const notes = S.live.notices || [];
      if (lastNotice === null) lastNotice = notes.length ? notes[notes.length - 1].id : 0;
      for (const n of notes) if (n.id > lastNotice) { lastNotice = n.id; toast(n.text, n.kind, n.ms); }
      refresh();
      mood(S);
      countFolds();
      listeners.forEach(fn => { try { fn(S); } catch (e) { console.error(e); } });
      if (page) try { pages[current]?.mod?.tick?.(S); } catch (e) { console.error(e); }
    }
  } catch (e) { /* busy app or gone: try again */ }
  poll.busy = false;
  poll.t = setTimeout(poll, poll.again ? 0 : document.hidden ? 3000 : 1000);
  poll.again = false;
}

async function boot() {
  META = await api.meta();
  S = await api.state();
  call('POST', '/api/do', { action: 'items.info', args: {} }).then(j => {
    for (const [n, c] of Object.entries(j.result?.colours || {})) hues[squash(n)] = c;
  }).catch(() => { /* no dots */ });
  buildNav();
  document.getElementById('go').replaceWith(Object.assign(runButton(), { id: 'go' }));
  addEventListener('resize', movePill);
  document.addEventListener('visibilitychange', () => document.hidden || poll());
  mood(S);
  if (!S.settings.setup_done) await (await import('./intro.js')).first();
  await show((location.hash || '#dashboard').slice(1));
  poll();
}

boot().catch(e => toast('Could not reach Lacus Makro: ' + e.message, 'bad', 15000));
