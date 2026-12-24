// Accounts page part: alt windows, Anti-AFK per alt, RAM, Roblox settings, logs, Windows tools.
import { h, card, row, toggle, number, select, button, buttons, modal, api, toast, S } from '../app.js';
import { ask, below, cap } from './macro.js';

let el = {};
const ACT = [['', 'Default'], ['jump', 'Jump'], ['ws', 'Walk'], ['zoom', 'Zoom'], ['off', 'Off']];
const MENU = [['', 'Same'], ['skip', 'Skip'], ['jump', 'Jump'], ['ws', 'Walk'], ['zoom', 'Zoom']];
const line = (...kids) => h('div', { class: 'line' }, ...kids);
const bad = e => toast(cap(e.message), 'bad', 5000);

function pick(opts, label, value, on) {
  const s = h('select', { class: 'in', 'aria-label': label }, opts.map(([v, l]) => h('option', { value: v, text: l })));
  s.value = value;
  s.addEventListener('change', () => on(s.value));
  return s;
}

function afkSet(id, k, v) {         // one alt's option into multi_afk_accounts; defaults are left out
  const all = structuredClone(S.settings.multi_afk_accounts || {});
  const o = all[id] = { ...(all[id] || {}), [k]: v };
  for (const [kk, vv] of Object.entries(o)) if (vv === '' || vv === false) delete o[kk];
  if (!Object.keys(o).length) delete all[id];
  return api.set('multi_afk_accounts', all).catch(bad);
}

function afkRow(a) {
  const o = (S.settings.multi_afk_accounts || {})[a.id] || {};
  const hold = h('input', { class: 'in n', inputmode: 'numeric', style: 'width:64px', 'aria-label': `Key hold for ${a.name}` });
  hold.value = String(o.hold_ms ?? 400);
  hold.addEventListener('change', () => { const v = parseInt(hold.value, 10); if (!Number.isNaN(v)) afkSet(a.id, 'hold_ms', v); });
  const alt = h('input', { class: 'sw', type: 'checkbox', 'aria-label': `Take turns for ${a.name}` });
  alt.checked = !!o.alternate;
  alt.addEventListener('change', () => afkSet(a.id, 'alternate', alt.checked));
  return h('div', { class: 'line', style: 'padding:8px 0;border-top:1px solid var(--line-soft)' },
    h('span', { text: a.name, title: a.name, style: 'width:140px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap' }),
    pick(ACT, `Action for ${a.name}`, o.action || '', v => afkSet(a.id, 'action', v)),
    'in menu', pick(MENU, `In the menu, for ${a.name}`, o.menu || '', v => afkSet(a.id, 'menu', v)),
    'hold', hold, 'ms', 'take turns', alt,
    button('Test', 'win_afk_test', { args: { user_id: a.id }, title: 'One action now' }));
}

function afkCard() {
  el.afkLate = h('p', { class: 'note bad', role: 'status' });
  el.afkRows = h('div');
  return card({ cls: 'pad' },
    h('div', { class: 'head' }, h('h2', { class: 'h', text: 'Anti-AFK per alt' }),
      buttons(button('Test all', 'win_afk_test', { title: 'One action now in every alt' }))),
    h('p', { class: 'hp', text: 'Default uses the Anti-AFK action above. In menu: before the alt is in a server. '
      + 'Take turns: jump, walk and zoom in turn' }),
    el.afkLate, el.afkRows);
}

function windowsCard() {
  const save = button('Save', async () => {
    const g = await api.do('win_save_spot');
    toast(`Saved ${g.multi_win_w} x ${g.multi_win_h} at ${g.multi_win_x}, ${g.multi_win_y}`, 'good');
  });
  return card({ title: 'Alt windows' },
    row('Place new windows', 'Each new alt window goes to the saved spot and size, again until it stays there',
      select('multi_win_place', { label: 'Place new windows' })),
    row('Spot', 'Top-left corner, in screen pixels', line(
      number('multi_win_x', { width: 72, label: 'Left' }), number('multi_win_y', { width: 72, label: 'Top' }))),
    row('Size', 'Game picture size. Small, like 200 x 150, saves GPU', line(
      number('multi_win_w', { width: 72, label: 'Width' }), 'x', number('multi_win_h', { width: 72, label: 'Height' }))),
    row('Save spot', 'Takes the spot and size of the first alt window', save),
    toggle('multi_win_bare', 'No title bar', 'Only the game picture, for the smallest windows'),
    toggle('multi_one_window', 'One window per alt', 'An alt with a second game window is closed and starts again'),
    toggle('multi_strap_one', 'One launcher helper', 'Closes extra Bloxstrap or Fishstrap helpers left running, keeps the oldest'),
    toggle('multi_popups', 'Close launcher errors', 'Closes Bloxstrap or Fishstrap "Connectivity error" popups'));
}

function memoryCard() {
  return card({ title: 'Alt RAM' },
    row('Trim every', 'Seconds between trims while Trim RAM is on', number('multi_trim_s', { width: 72, label: 'Seconds between trims' })),
    row('Trim above', 'MB an alt uses before it is trimmed, 0 for every alt', number('multi_trim_mb', { width: 80, label: 'Trim above MB' })),
    toggle('multi_ram_cap', 'RAM cap', 'Holds each alt under this; past it Windows moves memory to disk, which can make it slow',
      below('multi_ram_cap', line(number('multi_ram_cap_mb', { width: 80, label: 'RAM cap MB' }), 'MB, until the alt closes'))));
}

async function openEditor() {
  if (el.rs.style.display !== 'none') { el.rs.style.display = 'none'; return; }
  let rows;
  try { rows = await api.do('win_rs_read'); } catch (e) { bad(e); return; }
  const changed = {};
  const list = h('div', { style: 'max-height:360px;overflow:auto' }, rows.map(([name, kind, v]) => {
    const input = kind === 'bool'
      ? h('input', { class: 'sw', type: 'checkbox', 'aria-label': name })
      : h('input', { class: 'in n', style: 'width:160px', spellcheck: 'false', 'aria-label': name });
    if (kind === 'bool') input.checked = v === 'true'; else input.value = v;
    input.addEventListener('change', () => { changed[name] = kind === 'bool' ? String(input.checked) : input.value; });
    const r = h('div', { class: 'line', style: 'justify-content:space-between;padding:4px 0' }, h('span', { text: name }), input);
    r._name = name.toLowerCase();
    return r;
  }));
  const find = h('input', { class: 'in', placeholder: 'Find', 'aria-label': 'Find a setting', style: 'width:100%;text-align:left' });
  find.addEventListener('input', () => { for (const r of list.children) r.hidden = !r._name.includes(find.value.toLowerCase()); });
  const save = button('Save changes', async () => {
    if (!Object.keys(changed).length) { toast('Nothing changed'); return; }
    const n = await api.do('win_rs_write', { values: changed });
    for (const k of Object.keys(changed)) delete changed[k];
    toast(`${n} saved, for Roblox opened after this`, 'good');
  }, { kind: 'b2 yes' });
  el.rs.replaceChildren(find, list, buttons(save));
  el.rs.style.display = 'flex';
}

function settingsCard() {
  el.lock = h('input', { class: 'sw', type: 'checkbox', 'aria-label': 'Lock Roblox settings' });
  el.lock.addEventListener('change', async () => {
    try { await api.do('win_rs_lock', { on: el.lock.checked }); } catch (e) { bad(e); el.lock.checked = !el.lock.checked; }
  });
  el.prof = h('select', { class: 'in', 'aria-label': 'Profile' });
  const name = () => el.prof.value || (toast('Save a profile first', 'bad'), '');
  const prof = (what, n) => api.do('win_rs_profile', { do: what, name: n });
  const saveAs = button('Save as', async () => {
    const n = await modal({ title: 'Save Roblox settings', field: { value: '' }, safe: null,
      text: 'A name for this copy of your Roblox settings.', buttons: [['Cancel', null], ['Save', true]] });
    if (typeof n === 'string' && n.trim()) { await prof('save', n.trim()); toast(`Saved ${n.trim()}`, 'good'); }
  });
  const apply = button('Apply', async () => {
    const n = name();
    if (n && await ask('Apply profile', `Roblox opened after this uses ${n}. A Roblox open now can write over it when it closes, unless Lock is on.`, 'Apply')) {
      await prof('apply', n); toast(`${n} applied`, 'good');
    }
  });
  const del = button('Delete', async () => {
    const n = name();
    if (n && await ask('Delete profile', `Delete ${n}?`, 'Delete')) await prof('delete', n);
  });
  el.rs = h('div', { style: 'display:none;flex-direction:column;gap:8px;padding-top:8px' });
  return card({ title: 'Roblox settings' },
    h('p', { class: 'hp', text: 'One settings file for every account on this Windows user, your main too' }),
    row('FPS limit', 'Every Roblox opened after Start runs at most this, walks timed to it. 0 for no limit, 10 at least (below that most fish get away), 20 or more catches best',
      number('multi_fps_cap', { width: 64, label: 'FPS limit' })),
    row('Lock', "Read-only, so Roblox can't change them back", el.lock),
    row('Profiles', 'Saved copies of your Roblox settings', line(el.prof, saveAs, apply, del)),
    row('Edit values', 'Every value in the settings file', button('Open', openEditor)),
    el.rs);
}

function logsCard() {
  return card({ title: 'Roblox logs' },
    toggle('multi_logs_clean', 'Delete old logs', 'Every hour while alts run. Never a newest one or one in use',
      below('multi_logs_clean', line('older than', number('multi_logs_h', { width: 64, label: 'Hours' }), 'hours'))),
    row('Clean now', 'Deletes logs older than that now', button('Clean', async () => toast(await api.do('win_clean_logs'), 'good'))));
}

function toolsCard() {
  el.multi = h('span', { class: 'hp' });
  el.heap = h('span', { class: 'hp' });
  const check = button('Check', async () => toast(await api.do('win_multi_check'), 'good'));
  const wait = button('Wait', async () => toast(cap(await api.do('win_multi_fix', { close: false }))), { title: 'Fixes it once every Roblox has closed' });
  const fix = button('Fix', async () => {
    if (await ask('Fix multi-instance', 'Closes every Roblox on this PC, your main account too, then lets several open again.', 'Close Roblox'))
      toast(cap(await api.do('win_multi_fix', { close: true })));
  });
  const sync = button('Sync', async () => {
    if (await ask('Sync clock', 'Sets the Windows clock from the internet. Windows may ask for admin.', 'Sync'))
      toast(cap(await api.do('win_clock_sync')));
  });
  const raise = button('Raise', async () => {
    if (await ask('More windows', 'Changes a Windows system setting (desktop heap) to 128 MB so more Roblox windows can open. '
      + 'Windows asks for admin, and it works after a PC restart. The old value is saved: Put back restores it.', 'Raise'))
      toast(cap(await api.do('win_heap')), 'good', 5000);
  });
  const undo = button('Put back', async () => {
    if (await ask('Put back', 'Puts the desktop heap back as it was. Windows asks for admin, and it works after a PC restart.', 'Put back'))
      toast(cap(await api.do('win_heap', { undo: true })), 'good', 5000);
  });
  return card({ title: 'Windows tools' },
    row('Multi-instance', 'Several Roblox at once. Fix when only one opens', el.multi, buttons(check, wait, fix)),
    toggle('multi_clock_start', 'Sync clock at start', 'Sets the Windows clock when alts start. Windows may ask for admin each time'),
    row('Sync clock now', 'A wrong clock can stop Roblox joining', sync),
    row('More windows', 'Past about 15 windows Windows runs out of room. Admin and a PC restart', el.heap, buttons(raise, undo)));
}

export default {
  build() {
    el = {};
    return [afkCard(), windowsCard(), memoryCard(), settingsCard(), logsCard(), toolsCard()];
  },

  tick(s) {
    const L = s.live;
    const alts = L.alts || [];
    const key = alts.map(a => a.id + '\n' + a.name).join('\n');
    if (el.afkRows._key !== key) {
      el.afkRows._key = key;
      el.afkRows.replaceChildren(...(alts.length ? alts.map(afkRow) : [h('p', { class: 'empty', text: 'No alts yet' })]));
    }
    const late = L.win_afk_late || [];
    el.afkLate.textContent = late.length ? `Anti-AFK overdue: ${late.join(', ')}. Your main is busy, so alts wait their turn` : '';
    el.afkLate.hidden = !late.length;
    el.multi.textContent = cap(L.win_multi || 'not checked');
    el.heap.textContent = L.win_heap ? `${L.win_heap} KB now` : '';
    if (document.activeElement !== el.lock) el.lock.checked = !!L.win_rs_locked;
    const profs = L.win_rs_profiles || [];
    if (el.prof._key !== profs.join('\n')) {
      el.prof._key = profs.join('\n');
      const was = el.prof.value;
      el.prof.replaceChildren(...profs.map(n => h('option', { value: n, text: n })));
      if (profs.includes(was)) el.prof.value = was;
    }
  },
};
