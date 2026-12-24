// Accounts: the Roblox windows that are open, found by themselves. No sign-in is needed or kept.
import { h, card, row, toggle, text, button, buttons, dot, swap, enterList, animateNumber, modal, api, toast } from '../app.js';
import { below } from './macro.js';
import finds from './accounts_finds.js';

let el = {};
const uptime = s => s >= 3600 ? `${s / 3600 | 0}h ${String((s / 60 | 0) % 60).padStart(2, '0')}m` : `${s / 60 | 0}m`;
const keyOf = a => a.pid + '\n' + a.id + '\n' + a.name;

function windowRow(a) {
  const main = button('Main', async () => {
    await api.do('account_main', { id: a.id });
    toast(`${a.name} is the account the macro plays on`, 'good');
  }, { title: 'The macro plays on this window' });
  const name = button('Rename', async () => {
    const v = await modal({ title: 'Name in Discord', text: 'How this account is called in your webhooks. Leave it empty for its Roblox name.',
      field: { value: a.name }, buttons: [['Cancel', null], ['Save', true]], safe: null });
    if (typeof v === 'string') await api.do('account_name', { id: a.id, name: v.trim() });
  });
  const server = button('Server link', async () => {      // the saved link never comes back to the page
    const v = await modal({ title: `${a.name}'s server`, field: { value: '' }, safe: null,
      text: 'Private server link put under the posts about this account. Leave it empty to use your main server link.',
      buttons: [['Cancel', null], ['Save', true]] });
    if (typeof v !== 'string') return;
    const own = await api.do('account_link', { id: a.id, link: v.trim() });
    toast(own ? `${a.name} has its own link` : `${a.name} uses your main link`, 'good');
  });
  const status = h('span', { class: 'status' });
  const r = h('div', { class: 'alt no-pick' }, h('span', { class: 'name', text: a.name, title: a.name }), status, buttons(main, name, server));
  r._main = main;
  r._all = [main, name, server];
  r._status = status;
  return r;
}

export default {
  render(root, head) {
    root.classList.add('mm', 'acc');
    el.count = h('span', { class: 'n' });
    head.append(h('span', {}, el.count, ' open'));

    el.list = h('div', { class: 'alts' });
    const list = card({ cls: 'alts-card' },
      h('div', { class: 'head' }, h('h2', { class: 'h', text: 'Open Roblox windows' })),
      h('p', { class: 'hp', text: 'Open your accounts yourself, however you like. Each window and its account name are found through Roblox\'s own log files, '
        + 'so biomes and merchants are posted with the right name. No cookie, no password' }),
      el.list);

    el.held = h('span', { class: 'note' });
    const opts = card({},
      toggle('accounts_on', 'Watch other windows', 'Off: only the account the macro plays on is followed'),
      toggle('accounts_multi', 'Allow several Roblox windows', 'Roblox normally closes the first window when you open a second one. '
        + 'Turn this on before you open Roblox', below('accounts_multi', el.held)),
      toggle('multi_merchants', 'Merchants from other accounts', 'Posts a merchant another account sees in its server, once per server. Needs Merchant detection on'),
      toggle('multi_hook_skip_unknown', 'Skip posts without a name', 'Posts nothing while the account has no name yet or there is no private server link'),
      toggle('multi_hook_hourly', 'Hourly accounts report', 'Accounts, servers and what was found in the last hour. Empty link = your Discord webhook',
        below('multi_hook_hourly', h('div', { class: 'line' },
          text('multi_hook_report', { secret: true, width: 260, placeholder: 'https://', label: 'Report webhook' }),
          button('Send now', async () => { await api.do('hooks_report'); toast('Report sent', 'good'); })))));

    el.servers = h('div', { class: 'servers' });
    const servers = card({ cls: 'pad' }, h('h2', { class: 'h', style: 'margin-top:0', text: 'Servers' }), el.servers);

    const legacy = card({ title: 'Legacy accounts' },
      toggle('multi_on', 'Old account manager', 'Starts alts by itself and does things in their windows. It needs the .ROBLOSECURITY cookie of every alt, '
        + 'which is why it is off. On: it gets its own page in the menu'),
      row('Which one do I need?', 'To see biomes of several accounts, this page is enough. Legacy is only for starting and restarting alts without you'));
    root.append(list, opts, servers, ...finds.build(), legacy);
  },

  tick(s) {
    finds.tick(s);
    const L = s.live, all = L.account_windows || [];
    animateNumber(el.count, all.length);
    el.held.textContent = L.multi_held ? 'Works: open as many as you like' : 'Not yet: a Roblox opened earlier is in the way. Close every Roblox, then turn this off and on';
    enterList(el.list, all.length ? all : [null], a => a ? keyOf(a) : '', a => a ? windowRow(a)
      : h('p', { class: 'empty', text: 'No Roblox window open' }));
    for (const r of el.list.children) {
      const a = all.find(x => keyOf(x) === r._key);
      if (!a) continue;
      for (const b of r._all) b.disabled = !a.found;
      r._main.hidden = a.main;
      const facts = [a.main ? 'Main' : '', a.found ? 'Open ' + uptime(a.up) : 'Waiting for it to join a game', a.legacy ? 'started by Legacy' : '',
        a.link ? 'own link' : '', a.server];
      const now = [...facts, a.biome, a.colour].join('\n');
      if (r._status._was === now) continue;
      const fill = () => r._status.replaceChildren(h('span', { text: facts.filter(Boolean).join('   ') }),
        ...(a.biome ? [dot(a.colour), h('span', { text: a.biome })] : []));
      r._status._was === undefined ? fill() : swap(r._status, fill);
      r._status._was = now;
    }

    const rows = L.servers || [];
    const said = r => (r.merchants || []).map(([n, at]) => `${n} ${at}`).join('   ');
    enterList(el.servers, rows.length ? rows : [null], r => r ? [r.server, r.biome, r.accounts, said(r)].join('\n') : '', r => r
      ? h('div', { class: 'srv' }, h('span', { class: 'n id', text: r.server }),
        h('span', { class: 'biome' }, r.biome ? dot(r.colour) : null, r.biome || 'Biome not seen yet'),
        h('span', { class: 'who', text: [r.accounts, said(r)].filter(Boolean).join('   '), title: r.accounts }))
      : h('p', { class: 'empty', text: 'Nothing yet: press Start, then every open account is followed' }));
  },
};
