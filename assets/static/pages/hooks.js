// The list of extra webhooks on the Discord page. Every one that fits a message gets it, all at the same time.
import { h, card, row, button, buttons, enterList, enter, api, toast, S } from '../app.js';
import { ask, cap } from './macro.js';
import { burst } from '../fx.js';

let el = {};
const MODES = [['', 'Auto'], ['off', 'Off'], ['post', 'Post'], ['ping', 'Ping']];
const input = (label, props = {}) => h('input', { class: 'in', spellcheck: 'false', autocomplete: 'off', 'aria-label': label,
  style: 'width:100%;text-align:left', ...props });

function pick(choices, now, label) {                 // one of these
  const box = h('div', { class: 'chips', role: 'group', 'aria-label': label });
  box._v = now;
  const btns = choices.map(([v, l]) => h('button', { class: 'ch', type: 'button', text: l, 'aria-pressed': String(v === now),
    onclick: () => { box._v = v; btns.forEach((b, i) => b.setAttribute('aria-pressed', String(choices[i][0] === v))); } }));
  box.append(...btns);
  return box;
}

function many(choices, on, label) {                  // any of these
  const box = h('div', { class: 'chips', role: 'group', 'aria-label': label }, choices.map(([v, l]) => h('button', { class: 'ch', type: 'button',
    text: l, 'data-v': v, 'aria-pressed': String(on.includes(v)),
    onclick: e => e.target.setAttribute('aria-pressed', String(e.target.getAttribute('aria-pressed') !== 'true')) })));
  box._picked = () => [...box.children].filter(b => b.getAttribute('aria-pressed') === 'true').map(b => b.dataset.v);
  return box;
}

function editor() {                                  // add or change one webhook
  const name = input('Name', { placeholder: 'Name, for example Friends server' });
  const url = input('Webhook link', { type: 'password' });
  const body = h('div');
  const form = h('form', { class: 'add', hidden: true, autocomplete: 'off' }, name, url, body,
    buttons(h('button', { class: 'b2', type: 'button', text: 'Cancel', onclick: () => { form.hidden = true; url.value = ''; } }),
      h('button', { class: 'b2 yes', type: 'submit', text: 'Save' })));
  let at = null, on = true, kinds, who, rows = [];
  form._open = i => {
    at = i;
    const k = (S.live.webhooks || [])[i] || {};
    on = k.on !== false;
    name.value = k.name || '';
    url.value = '';
    url.placeholder = i === null ? 'https://discord.com/api/webhooks/...' : 'Saved. Paste a new link only to change it';
    kinds = many(S.live.hook_kinds || [], k.kinds || ['biome', 'merchant', 'macro'], 'What it gets');
    who = many((S.live.hooks_accounts || []).map(n => [n, n]), k.accounts || [], 'Accounts');
    rows = (S.live.hooks_biomes || []).map(b => {
      const mode = pick(MODES, (k.modes || {})[b] || '', b + ' mode');
      const role = input(b + ' role id', { placeholder: 'Role id', inputmode: 'numeric', style: 'width:150px;text-align:left' });
      role.value = (k.roles || {})[b] || '';
      return { b, mode, role, el: row(cap(b.toLowerCase()), '', mode, role) };
    });
    const some = Object.keys(k.modes || {}).length + Object.keys(k.roles || {}).length > 0;
    body.replaceChildren(h('p', { class: 'hp', text: 'What it gets' }), kinds,
      h('p', { class: 'hp', style: 'margin-top:12px', text: who.children.length ? 'Only from these accounts (none picked = every account)'
        : 'Gets posts from every account. Open your accounts first to pick some of them here' }), who,
      h('details', { style: 'margin-top:12px', open: some }, h('summary', { style: 'cursor:pointer', text: 'Biomes and pings' }),
        h('p', { class: 'hp', text: 'Auto pings rare biomes and posts the rest. Ping uses the role id when given, else @everyone' }), rows.map(r => r.el)));
    form.hidden = false;
    enter(form, -6);
    name.focus();
  };
  form.addEventListener('submit', async e => {
    e.preventDefault();
    const hook = { name: name.value.trim(), url: url.value.trim(), on, kinds: kinds._picked(), accounts: who._picked(), modes: {}, roles: {} };
    for (const r of rows) {
      if (r.mode._v) hook.modes[r.b] = r.mode._v;
      if (r.role.value.trim()) hook.roles[r.b] = r.role.value.trim();
    }
    try {
      S.live.webhooks = await api.do('hook_save', { index: at, hook });
      form.hidden = true;
      url.value = '';
      draw(S.live.webhooks);
      toast('Webhook saved', 'good');
    } catch (err) { toast(cap(err.message), 'bad', 5000); }
  });
  return form;
}

function facts(k) {
  const names = Object.fromEntries(S.live.hook_kinds || []);
  const pings = Object.entries(k.modes || {}).filter(([, m]) => m === 'ping').map(([b]) => cap(b.toLowerCase()));
  const offs = Object.values(k.modes || {}).filter(m => m === 'off').length;
  return [k.on === false ? 'Off' : '', (k.kinds || []).map(x => names[x] || x).join(', ') || 'Nothing picked',
    (k.accounts || []).length ? k.accounts.join(', ') : 'every account',
    pings.length ? 'pings ' + pings.slice(0, 3).join(', ') + (pings.length > 3 ? ` and ${pings.length - 3} more` : '') : '',
    offs ? `${offs} biome${offs > 1 ? 's' : ''} off` : '', k.url].filter(Boolean).join('   ');
}

function hookRow(k, i) {
  const title = k.name || 'Webhook ' + (i + 1);
  const sw = h('input', { class: 'sw', type: 'checkbox', 'aria-label': 'Use ' + title });
  sw.checked = k.on !== false;
  sw.addEventListener('change', async () => {
    try { draw(await api.do('hook_on', { index: i, on: sw.checked })); }
    catch (e) { sw.checked = !sw.checked; toast(cap(e.message), 'bad', 5000); }
  });
  const text = facts(k);
  return h('div', { class: 'alt hook-row' + (k.on === false ? ' off' : '') }, sw, h('span', { class: 'name', text: title, title }),
    h('span', { class: 'status', title: text }, h('span', { text })), buttons(
      button('Edit', () => el.edit._open(i)),
      button('Test', async () => { el.want = await api.do('hook_row_test', { index: i }); }),
      button('Remove', async () => {
        if (!await ask('Remove webhook', `Remove ${title}?`, 'Remove')) return;
        el.edit.hidden = true;             // the numbers of the rows change
        draw(await api.do('hook_remove', { index: i }));
      })));
}

function draw(list) {
  enterList(el.list, list.length ? list : [null], k => k ? JSON.stringify(k) + list.indexOf(k) : '', k => k ? hookRow(k, list.indexOf(k))
    : h('p', { class: 'empty', text: 'None yet. Good for a second Discord server, for one account, or only for merchants' }));
}

// Paste a link (or several) and it is in. What it gets can be narrowed down with Edit.
export function quickAdd(after = () => {}) {
  const url = input('New webhook link', { placeholder: 'Paste another webhook link here. Several at once work too', style: 'text-align:left' });
  const name = input('Name of the new webhook', { placeholder: 'Name (optional)', maxlength: 40, style: 'width:150px;flex:none;text-align:left' });
  const add = h('button', { class: 'b2 yes', type: 'submit', text: 'Add webhook' });
  const form = h('form', { class: 'dc-line dc-add', autocomplete: 'off' }, name, url, add);
  form.addEventListener('submit', async e => {
    e.preventDefault();
    const links = url.value.match(/https:\/\/[^\s,;]+/g) || [];
    if (!links.length) { toast('Paste a link that starts with https://', 'bad', 4000); url.focus(); return; }
    add.disabled = true;
    let done = 0;
    for (const [i, one] of links.entries()) {
      const title = name.value.trim() && links.length > 1 ? `${name.value.trim()} ${i + 1}` : name.value.trim();
      try { S.live.webhooks = await api.do('hook_save', { index: null, hook: { name: title, url: one, on: true } }); done++; }
      catch (err) { toast(cap(err.message), 'bad', 5000); }
    }
    add.disabled = false;
    if (!done) return;
    url.value = name.value = '';
    toast(done > 1 ? `${done} webhooks added` : 'Webhook added', 'good');
    burst(add, 9, 50);
    after(S.live.webhooks);
  });
  return form;
}

export default {
  build() {
    el.edit = editor();
    el.list = h('div', { class: 'alts' });
    el.gate = h('p', { class: 'hp dc-hp', style: 'padding-bottom:12px' });
    return h('div', { class: 'dc-more' },
      h('p', { class: 'dc-lb', text: 'More webhooks' }), quickAdd(draw),
      h('p', { class: 'hp dc-hp', text: 'Edit one to give it only some messages, accounts or biomes' }),
      el.edit, el.list, el.gate);
  },
  tick(s) {
    const L = s.live, t = L.hook_test;
    draw(L.webhooks || []);
    if (t && el.want && t.n === el.want && t.state !== 'sending') {
      el.want = null;
      toast(t.text, t.state === 'ok' ? 'good' : 'bad', 5000);
    }
    const g = L.hooks_gate || {};
    el.gate.textContent = `This session: ${g.sent || 0} sent, ${g.failed || 0} failed, ${g.limited || 0} rate limited` +
      (g.queued ? `, ${g.queued} waiting` : '') + (g.paused > 0 ? `, paused ${g.paused} s` : '');
  },
};
