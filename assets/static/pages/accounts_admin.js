// Accounts page: multi_admin. Bulk actions, Account Manager import, clean up, backups.
import { h, card, row, button, buttons, enterList, enter, swap, api, toast, S } from '../app.js';
import { ask, cap } from './macro.js';

const el = {};
const picked = new Set();
const open = new Set();
const FLAGS = [['nolink', 'No own server'], ['bad', 'Sign-in refused'], ['off', 'Turned off']];

const dur = s => s >= 86400 ? `${s / 86400 | 0}d ${(s / 3600 | 0) % 24}h`
  : s >= 3600 ? `${s / 3600 | 0}h ${String((s / 60 | 0) % 60).padStart(2, '0')}m` : `${Math.max(1, s / 60 | 0)}m`;
const ago = t => !t ? 'Never' : Date.now() / 1000 - t < 60 ? 'Just now' : dur(Date.now() / 1000 - t) + ' ago';
const plural = (n, word) => `${n} ${word}${n === 1 ? '' : 's'}`;

function plain(label, value = '', { type = 'text', width = 220 } = {}) {
  const e = h('input', { class: 'in', type, spellcheck: 'false', autocomplete: 'off', 'aria-label': label,
    style: `width:${width}px;text-align:left` });
  e.value = value;
  return e;
}

function sw(label, on = false) {
  const e = h('input', { class: 'sw', type: 'checkbox', 'aria-label': label });
  e.checked = on;
  return e;
}

function shown(rows) {
  const q = el.q.value.trim().toLowerCase();
  return q ? rows.filter(a => [a.name, a.id, a.biome, a.group, a.note].some(x => String(x || '').toLowerCase().includes(q))) : rows;
}

async function bulk(action, said, question) {
  const ids = [...picked];
  if (!ids.length) { toast('Pick alts first: tick them, or Select shown', 'bad', 4000); return; }
  if (question && !await ask(question[0], question[1](ids.length), question[2])) return;
  toast(said(await api.do(action, { ids }), ids.length), 'good');
}

function chipsOf(a) {
  return [a.running ? (a.in ? 'In server' : 'Joining') : 'Stopped', !a.on && 'Turned off', a.hidden && 'Hidden',
    a.bad && 'Sign-in refused', a.exempt && 'No limit', a.link && 'Own server', a.group, a.biome].filter(Boolean);
}

function details(a) {
  return [`Last launched ${ago(a.launched).toLowerCase()}`, `Last active ${a.running && a.in ? 'now' : ago(a.active).toLowerCase()}`,
    `In game for ${a.ingame ? dur(a.ingame) : 'no time'}`,
    `Last merchant ${a.merchant ? `${a.merchant[0]} ${new Date(a.merchant[1] * 1000).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}` : 'none seen'}`,
    `Anti-AFK last ran ${a.afk ? ago(a.afk).toLowerCase() : 'not yet'}`, a.note && `Note: ${a.note}`].filter(Boolean).join('   ');
}

function altRow(a) {
  const pick = sw('Pick ' + a.name);
  pick.addEventListener('change', () => { pick.checked ? picked.add(a.id) : picked.delete(a.id); tick(S); });
  const info = h('p', { class: 'hp', hidden: true, style: 'grid-column:2 / -1;margin:0 0 10px;white-space:pre-wrap' });
  const more = button('Details', () => { open.has(a.id) ? open.delete(a.id) : open.add(a.id); tick(S); });
  const r = h('div', { class: 'alt' }, pick, h('span', { class: 'name', text: a.name, title: a.name }),
    h('span', { class: 'status' }), buttons(more, button('Edit', () => el.edit._open(a.id))), info);
  [r._pick, r._chips, r._info] = [pick, r.children[2], info];
  return r;
}

function editForm() {
  const note = plain('Note', '', { width: 260 }), group = plain('Group', '', { width: 260 });
  const ping = plain('Discord user ids', '', { width: 260 }), free = sw('No window limit');
  const title = h('p', { class: 'hp' });
  const form = h('form', { class: 'add', hidden: true, autocomplete: 'off' }, title,
    row('Note', 'Only for you', note), row('Group', 'Search finds it', group),
    row('Ping', 'Discord user ids to ping in this alt\'s posts, spaces between', ping),
    row('No window limit', 'Always started, never counted against the window limit', free),
    buttons(h('button', { class: 'b2', type: 'button', text: 'Cancel', onclick: () => { form.hidden = true; } }),
      h('button', { class: 'b2 yes', type: 'submit', text: 'Save' })));
  form.addEventListener('submit', async e => {
    e.preventDefault();
    try {
      await api.do('admin_edit', { user_id: form._id, note: note.value, group: group.value, ping: ping.value, exempt: free.checked });
      form.hidden = true;
      toast('Saved', 'good');
    } catch (err) { toast(cap(err.message), 'bad', 5000); }
  });
  form._open = id => {
    const a = (S.live.admin_rows || []).find(x => x.id === id);
    if (!a) return;
    form._id = id;
    title.textContent = a.name;
    [note.value, group.value, ping.value, free.checked] = [a.note, a.group, a.ping, a.exempt];
    if (form.hidden) { form.hidden = false; enter(form, -6); }
    note.focus();
  };
  return form;
}

function manageCard() {
  el.q = plain('Search alts', '', { width: 220 });
  el.q.placeholder = 'Search name, id, biome, group';
  el.q.addEventListener('input', () => tick(S));
  el.count = h('span', { class: 'hp' });
  const all = button('Select shown', () => {
    const ids = shown(S.live.admin_rows || []).map(a => a.id);
    const every = ids.length && ids.every(i => picked.has(i));
    ids.forEach(i => every ? picked.delete(i) : picked.add(i));
    tick(S);
  });
  const ask2 = (title, verb) => [title, n => `${verb} ${plural(n, 'alt')}?`, title];
  const bar = buttons(
    button('Start', () => bulk('admin_start', n => `Starting ${plural(n, 'alt')}`)),
    button('Restart', () => bulk('admin_restart', n => `Restarting ${plural(n, 'alt')}`, ask2('Restart', 'Close and start again'))),
    button('Close', () => bulk('admin_close', n => `Closed ${plural(n, 'alt')}`, ask2('Close', 'Close Roblox for'))),
    button('Show', () => bulk('admin_show', n => `${plural(n, 'window')} shown`)),
    button('Hide', () => bulk('admin_hide', n => `${plural(n, 'window')} hidden, still running`)),
    button('Turn on', () => bulk('admin_enable', (_, n) => `${plural(n, 'alt')} turned on`)),
    button('Turn off', () => bulk('admin_disable', (_, n) => `${plural(n, 'alt')} turned off and closed`)),
    button('Clear flags', () => bulk('admin_clear', (_, n) => `Flags cleared on ${plural(n, 'alt')}`)),
    button('Delete', () => bulk('admin_delete', n => { picked.clear(); return `Deleted ${plural(n, 'alt')}`; },
      ['Delete alts', n => `Delete ${plural(n, 'alt')}? Their saved sign-ins go too. A backup is made first.`, 'Delete'])));
  el.edit = editForm();
  el.list = h('div', { class: 'alts' });
  return card({ cls: 'alts-card' },
    h('div', { class: 'head' }, h('h2', { class: 'h', text: 'Manage alts' }), el.count, buttons(el.q, all)),
    h('p', { class: 'hp', style: 'margin:0 0 8px', text: 'Tick alts, then act on them all. Hidden windows keep running' }),
    bar, el.edit, el.list);
}

function importCard() {
  const port = plain('Port', '7963', { width: 90 }), group = plain('Group'), pwd = plain('Password', '', { type: 'password' });
  const merge = sw('Merge with my alts', true), cookies = sw('Overwrite sign-ins'), links = sw('Overwrite servers');
  merge.addEventListener('change', () => { cookies.disabled = links.disabled = !merge.checked; });
  const go = button('Import', async () => {
    if (!merge.checked && !await ask('Replace alts', 'Every alt you have now is replaced by the imported ones. A backup is made first.', 'Replace')) return;
    await api.do('admin_import', { port: parseInt(port.value, 10) || 0, group: group.value.trim(), password: pwd.value,
      merge: merge.checked, cookies: cookies.checked, links: links.checked });
    pwd.value = '';
    toast('Asking Account Manager…');
  });
  return card({ cls: 'pad' }, h('h2', { class: 'h', style: 'margin-top:0', text: 'Import from Roblox Account Manager' }),
    h('p', { class: 'hp', text: 'Turn on Allow external connections and Allow GetCookie in Account Manager first' }),
    row('Port', 'Restart Account Manager after changing its port', port),
    row('Group', 'Empty imports every group', group),
    row('Password', 'Only if Account Manager has one', pwd),
    row('Merge with my alts', 'Off replaces every alt with the imported ones', merge),
    row('Overwrite sign-ins', 'Alts you already have take the sign-in from Account Manager', cookies),
    row('Overwrite servers', 'Alts you already have take the private server link from Account Manager', links),
    buttons(go));
}

function cleanCard() {
  const days = plain('Days', '30', { width: 72 }), useDays = sw('Not launched for', true), never = sw('Include never launched');
  const every = sw('Needs every flag');
  const flags = FLAGS.map(([v, l]) => h('button', { class: 'ch', type: 'button', 'aria-pressed': 'false', 'data-v': v, text: l }));
  const found = h('div', { class: 'servers' });
  let ids = [];
  const reset = () => { ids = []; found.replaceChildren(); del.hidden = true; };
  const del = button('Delete', async () => {
    if (!ids.length || !await ask('Delete alts', `Delete ${plural(ids.length, 'alt')}? Their saved sign-ins go too. A backup is made first.`, 'Delete')) return;
    const n = await api.do('admin_delete', { ids });
    ids.forEach(i => picked.delete(i));
    reset();
    toast(`Deleted ${plural(n, 'alt')}`, 'good');
  });
  del.hidden = true;
  const chips = h('div', { class: 'chips' }, flags);
  chips.addEventListener('click', e => {
    const b = e.target.closest('.ch');
    if (b) { b.setAttribute('aria-pressed', String(b.getAttribute('aria-pressed') !== 'true')); reset(); }
  });
  [days, useDays, never, every].forEach(x => x.addEventListener('change', reset));
  const look = button('Find', async () => {
    const got = await api.do('admin_match', { days: parseInt(days.value, 10) || 0, use_days: useDays.checked, never: never.checked,
      all: every.checked, flags: flags.filter(b => b.getAttribute('aria-pressed') === 'true').map(b => b.dataset.v) });
    ids = got.map(a => a.id);
    found.replaceChildren(...(got.length ? got.map(a => h('div', { class: 'srv two' }, h('span', { class: 'n id', text: a.id }),
      h('span', { class: 'who', text: a.name }))) : [h('p', { class: 'empty', text: 'No alt matches' })]));
    del.hidden = !ids.length;
    del.textContent = `Delete ${ids.length}`;
  });
  return card({ cls: 'pad' }, h('h2', { class: 'h', style: 'margin-top:0', text: 'Clean up' }),
    row('Not launched for', 'Days since Lacus Makro last started it. Off: flags alone', h('span', { class: 'line' }, days, ' days '), useDays),
    row('Include never launched', '', never),
    row('Flags', 'None picked: flags are ignored', chips),
    row('Needs every flag', 'Off: one is enough', every),
    buttons(look, del), found);
}

function backupCard() {
  el.backups = h('div', { class: 'servers' });
  return card({ cls: 'pad' }, h('h2', { class: 'h', style: 'margin-top:0', text: 'Backups' }),
    h('p', { class: 'hp', text: 'Alts, their notes and every setting. One a day while alts run, and before an import, delete or restore. '
      + 'Copy one out of the folder to keep it, put one in to bring it back. Sign-ins only open on this Windows user' }),
    buttons(button('Back up now', async () => toast('Saved ' + await api.do('admin_backup'), 'good')),
      button('Open folder', 'admin_backups_open')),
    el.backups);
}

function backupRow(name) {
  return h('div', { class: 'srv two', style: 'grid-template-columns:minmax(0, 1fr) auto' },
    h('span', { class: 'who', text: name.replace(/\.zip$/, '') }),
    button('Restore', async () => {
      if (!await ask('Restore backup', `Put back the alts and settings from ${name}? What you have now is backed up first.`, 'Restore')) return;
      const skipped = await api.do('admin_restore', { name });
      toast(skipped ? `Restored, ${plural(skipped, 'setting')} left as they were` : 'Restored', 'good');
    }));
}

function tick(s) {
  if (!el.list) return;
  const rows = s.live.admin_rows || [];
  for (const id of [...picked]) if (!rows.some(a => a.id === id)) picked.delete(id);
  el.count.textContent = picked.size ? `${picked.size} picked` : '';
  const list = shown(rows);
  enterList(el.list, list.length ? list : [null], a => a ? a.id + '\n' + a.name : rows.length ? 'none' : 'empty', a => a ? altRow(a)
    : h('p', { class: 'empty', text: rows.length ? 'No alt matches the search' : 'No alts yet' }));
  for (const r of el.list.children) {
    const a = list.find(x => x.id + '\n' + x.name === r._key);
    if (!a) continue;
    r._pick.checked = picked.has(a.id);
    r.classList.toggle('off', !a.on);
    const now = chipsOf(a).join('\n');
    if (r._chips._was !== now) {
      const fill = () => r._chips.replaceChildren(...chipsOf(a).map(c => h('span', { class: 'ch',
        style: 'height:22px;display:inline-flex;align-items:center;font-size:12px', text: c })));
      r._chips._was === undefined ? fill() : swap(r._chips, fill);
      r._chips._was = now;
    }
    r._info.hidden = !open.has(a.id);
    if (!r._info.hidden) r._info.textContent = details(a);
  }
  const names = s.live.admin_backups || [];
  enterList(el.backups, names.length ? names : [null], n => n || '', n => n ? backupRow(n) : h('p', { class: 'empty', text: 'No backup yet' }));
}

export default {
  build() { return [manageCard(), importCard(), cleanCard(), backupCard()]; },
  tick,
};
