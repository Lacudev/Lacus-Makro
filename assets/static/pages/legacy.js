// Legacy accounts: the old manager, which starts alts with saved Roblox sign-ins. The shell shows it only while multi_on.
import { h, card, row, toggle, number, button, buttons, dot, swap, enterList, enter, animateNumber, modal, api, toast, S, META } from '../app.js';
import { ask, below, cap } from './macro.js';
import p_launch from './accounts_launch.js';
import p_admin from './accounts_admin.js';
import p_windows from './accounts_windows.js';
import p_cpu from './accounts_cpu.js';
import p_sol from './accounts_sol.js';
import p_actions from './accounts_actions.js';
import p_web from './accounts_web.js';
const PARTS = [p_launch, p_admin, p_windows, p_cpu, p_sol, p_actions, p_web];     // M.J.JARAM features, one file each

let el = {};

function seg(key, label) {          // one of a choice setting, thumb slides to the picked one
  const choices = META.settings[key]?.choices || [];
  const thumb = h('span', { class: 'sg-thumb', 'aria-hidden': 'true' });
  const btns = choices.map(([v, l]) => h('button', { class: 'sg-b', type: 'button', 'data-v': v, 'aria-pressed': 'false', text: l }));
  const box = h('div', { class: 'sg', role: 'group', 'aria-label': label, style: `--n:${choices.length}` }, thumb, btns);
  const show = v => {
    const i = Math.max(0, choices.findIndex(c => c[0] === v));
    btns.forEach((b, j) => b.setAttribute('aria-pressed', String(j === i)));
    thumb.style.transform = `translateX(${i * 100}%)`;
  };
  box.addEventListener('click', async e => {
    const b = e.target.closest('.sg-b');
    if (!b) return;
    show(b.dataset.v);
    box._busy = true;
    try { await api.set(key, b.dataset.v); } catch (err) { toast(cap(err.message), 'bad', 5000); }
    box._busy = false;
    show(S.settings[key]);
  });
  box._show = show;
  show(S.settings[key]);
  return box;
}

function addForm() {
  const input = h('input', { class: 'in n', type: 'password', autocomplete: 'off', spellcheck: 'false',
    'aria-label': '.ROBLOSECURITY cookie', placeholder: 'Paste it here', style: 'width:100%;text-align:left' });
  const said = h('p', { class: 'note bad', role: 'alert' });
  const go = h('button', { class: 'b2 yes', type: 'submit', text: 'Add' });
  const form = h('form', { class: 'add', hidden: true, autocomplete: 'off' },
    h('p', { class: 'hp', text: "Paste the alt's .ROBLOSECURITY cookie. It is saved locked to this Windows user" }),
    input, said,
    buttons(h('button', { class: 'b2', type: 'button', text: 'Cancel', onclick: () => close() }), go));
  const close = () => { form.hidden = true; input.value = ''; said.textContent = ''; el.job = null; reset(); };
  const reset = () => { go.disabled = false; go.textContent = 'Add'; };
  form.addEventListener('submit', async e => {
    e.preventDefault();
    const value = input.value;
    input.value = '';               // as the tk box: cleared the moment it is sent
    if (!value.trim()) { said.textContent = 'Paste the cookie first'; input.focus(); return; }
    said.textContent = '';
    go.disabled = true;
    go.textContent = 'Adding…';
    try { el.job = (await api.do('add_alt', { cookie: value })).id; }
    catch (err) { said.textContent = cap(err.message); reset(); }
  });
  form._open = () => {
    if (!form.hidden) { input.focus(); return; }
    form.hidden = false;
    enter(form, -6);
    input.focus();
  };
  form._done = job => {             // the add finished: close, or say why not
    if (!el.job || job.id !== el.job || job.busy) return;
    el.job = null;
    if (job.error) { said.textContent = cap(job.error); reset(); input.focus(); } else close();
  };
  return form;
}

const uptime = s => s >= 3600 ? `${s / 3600 | 0}h ${String((s / 60 | 0) % 60).padStart(2, '0')}m` : `${s / 60 | 0}m`;   // per minute: one cross-fade a minute

function altRow(a) {
  const sw = h('input', { class: 'sw', type: 'checkbox', 'aria-label': 'Use ' + a.name });
  sw.addEventListener('change', async () => {
    sw._busy = true;
    try { await api.do('alt_on', { user_id: a.id, on: sw.checked }); }
    catch (e) { sw.checked = !sw.checked; toast(cap(e.message), 'bad', 5000); }
    sw._busy = false;
  });
  const status = h('span', { class: 'status' });
  const remove = button('Remove', async () => {
    if (await ask('Remove alt', `Remove ${a.name}? Its saved sign-in is deleted.`, 'Remove'))
      await api.do('remove_alt', { user_id: a.id });
  });
  const up = button('Up', async () => {
    if (await api.do('alt_up', { user_id: a.id })) setTimeout(() => enter(r, 4), 200);    // lands after the next poll moves it
  }, { title: 'Start this alt earlier' });
  const server = button('Server', async () => {      // the saved link never comes back to the page
    const link = await modal({ title: `${a.name}'s server`, field: { value: '' }, safe: null,
      text: 'Paste a private server link for this alt only. Leave it empty to use your main server.',
      buttons: [['Cancel', null], ['Save', true]] });
    if (typeof link !== 'string') return;
    const own = await api.do('alt_link', { user_id: a.id, link: link.trim() });
    toast(own ? `${a.name} uses its own server` : `${a.name} uses your main server`, 'good');
  }, { title: 'Its own private server' });
  const r = h('div', { class: 'alt' }, sw, h('span', { class: 'name', text: a.name, title: a.name }), status,
    buttons(up, server, remove));
  r._sw = sw;
  r._status = status;
  return r;
}

export default {
  render(root, head) {
    root.classList.add('mm', 'acc');
    el.count = h('span', { class: 'n' });
    el.countText = h('span');
    head.append(h('span', {}, el.count, el.countText));

    el.form = addForm();
    el.list = h('div', { class: 'alts' });
    const warn = card({ cls: 'pad' }, h('h2', { class: 'h', style: 'margin-top:0', text: 'This is the old manager' }),
      h('p', { class: 'hp', text: 'It keeps the .ROBLOSECURITY sign-in of every alt on this PC. Whoever gets such a cookie is signed in as that account, '
        + 'without a password. If you only want biomes from accounts you open yourself, use the Accounts page: it needs none of this' }));
    const alts = card({ cls: 'alts-card' },
      h('div', { class: 'head' }, h('h2', { class: 'h', text: 'Alts' }),
        buttons(button('Add', () => el.form._open()), button('Import from Roblox Account Manager', 'import_alts'))),
      h('p', { class: 'hp', text: 'Your main account is the one Roblox is signed in to on this PC; Lacus Makro opens it '
        + 'itself. Add only your other accounts here: one signed in on both would keep kicking itself' }),
      el.form, el.list);

    el.seg = seg('multi_afk_action', 'Anti-AFK action');
    const opts = card({},
      row('Window limit', 'Most alts open at once', number('multi_limit', { width: 64, label: 'Window limit' })),
      row('Time between starts', 'Seconds between opening one alt and the next',
        number('multi_stagger', { width: 64, label: 'Seconds between starts' })),
      toggle('multi_spares', 'Spares', 'Alts past the window limit wait, and take the place of one that will not start again. Up moves an alt earlier'),
      row('Fresh start after', 'Hours before an alt is closed and started again, 0 for never',
        number('multi_age_h', { width: 64, label: 'Hours before a fresh start' })),
      toggle('multi_lowcpu', 'Low CPU priority', 'Windows gives your main account the CPU first'),
      toggle('multi_afk', 'Anti-AFK', 'A short action in each alt window now and then',
        below('multi_afk', h('div', { class: 'line' }, 'every',
          number('multi_afk_min', { width: 56, label: 'Minutes between actions' }), 'min', el.seg))),
      toggle('multi_trim', 'Trim RAM', 'Frees memory from alt windows using a lot of it'),
      row('Tile windows', 'Puts the alt windows small, in a grid from the top left', button('Tile', 'tile_alts')),
      toggle('multi_low', 'Low graphics', 'Low quality and 30 FPS for every Roblox opened after this, your main account too'));

    el.servers = h('div', { class: 'servers' });
    const servers = card({ cls: 'pad' }, h('h2', { class: 'h', style: 'margin-top:0', text: 'Servers' }), el.servers);

    el.fix = button('Turn on', async () => {
      const on = !S.live.merchant_fix;
      if (on && !await ask('Merchant fix', 'Roblox on this PC stops downloading game files until you turn this off. '
        + 'Some looks and effects may be missing. Windows asks for admin.', 'Turn on')) return;
      await api.do('merchant_fix', { on });
      toast(`Merchant fix ${on ? 'on' : 'off'} for Roblox opened after this`, 'good');
    });
    el.seen = h('div', { class: 'servers seen' });
    const merchants = card({ cls: 'pad' }, h('h2', { class: 'h', style: 'margin-top:0', text: 'Merchants' }),
      toggle('multi_merchants', 'Merchants from alts', 'Posts a merchant an alt sees in another server, once per server. Needs Merchant detection on'),
      row('Merchant fix', 'Every merchant visit shows in every account. For Roblox opened after this', el.fix),
      el.seen);

    root.append(warn, alts, opts, servers, merchants, ...PARTS.flatMap(p => p.build()));
  },

  tick(s) {
    for (const p of PARTS) p.tick(s);
    const L = s.live;
    if (!el.seg._busy) el.seg._show(s.settings.multi_afk_action);
    el.form._done(L.alt_add || {});
    const alts = L.alts || [];
    const running = alts.filter(a => a.running).length;
    animateNumber(el.count, running);
    el.countText.textContent = ` of ${alts.length} running`;

    enterList(el.list, alts.length ? alts : [null], a => a ? a.id + '\n' + a.name : '', a => a ? altRow(a)
      : h('p', { class: 'empty', text: 'No alts yet: add one with its .ROBLOSECURITY cookie, or import them' }));
    for (const r of el.list.children) {
      const a = alts.find(x => x.id + '\n' + x.name === r._key);
      if (!a) continue;
      if (!r._sw._busy) r._sw.checked = a.on;
      r.classList.toggle('off', !a.on);
      const facts = [a.running ? 'Running ' + uptime(a.up) : 'Stopped', a.restarts ? `${a.restarts} restart${a.restarts > 1 ? 's' : ''}` : '',
        a.link ? 'own server' : '', a.server];
      const now = [...facts, a.biome, a.colour].join('\n');
      if (r._status._was === now) continue;
      const fill = () => r._status.replaceChildren(h('span', { text: facts.filter(Boolean).join('   ') }),
        ...(a.biome ? [dot(a.colour), h('span', { text: a.biome })] : []));
      r._status._was === undefined ? fill() : swap(r._status, fill);
      r._status._was = now;
    }

    const rows = L.servers || [];
    enterList(el.servers, rows.length ? rows : [null], r => r ? [r.server, r.biome, r.accounts].join('\n') : '', r => r
      ? h('div', { class: 'srv' }, h('span', { class: 'n id', text: r.server }),
        h('span', { class: 'biome' }, r.biome ? dot(r.colour) : null, r.biome || 'Biome not seen yet'),
        h('span', { class: 'who', text: r.accounts, title: r.accounts }))
      : h('p', { class: 'empty', text: 'No alt in a server yet' }));

    el.fix.textContent = L.merchant_fix ? 'Turn off' : 'Turn on';
    const seen = rows.filter(r => r.merchants && r.merchants.length);
    const said = r => r.merchants.map(([n, at]) => `${n} ${at}`).join('   ');
    enterList(el.seen, seen.length ? seen : [null], r => r ? r.server + '\n' + said(r) : '', r => r
      ? h('div', { class: 'srv two' }, h('span', { class: 'n id', text: r.server }),
        h('span', { class: 'who', text: said(r), title: r.accounts }))
      : h('p', { class: 'empty', text: 'No merchant seen yet' }));
  },
};
