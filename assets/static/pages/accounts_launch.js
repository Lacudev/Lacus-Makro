// Accounts page part: multi_launch. Launch order, join gate, idle checks, close timer, pause, close all.
import { h, card, row, toggle, number, text, button, buttons, enterList, api, toast } from '../app.js';
import { ask, below, cap } from './macro.js';

let el = {};

const left = s => s >= 3600 ? `${s / 3600 | 0}h ${String((s / 60 | 0) % 60).padStart(2, '0')}m` : `${Math.max(1, s / 60 | 0)}m`;

function altRow(a) {
  const name = h('span', { class: 'name', text: a.name, title: a.name });
  const status = h('span', { class: 'status' });
  const step = d => button(d > 0 ? '+' : '−', async () => {
    const v = Math.max(-3, Math.min(3, (el.rows.find(x => x.id === a.id)?.priority || 0) + d));
    await api.do('launch_priority', { user_id: a.id, value: v });
  }, { title: d > 0 ? 'Start earlier' : 'Start later' });
  const last = button('Last once', async () => {
    const on = await api.do('launch_last_once', { user_id: a.id });
    toast(on ? `${a.name} starts last, once` : `${a.name} back in its place`, 'good');
  }, { title: 'Start it after every other alt, one time' });
  const clear = button('Clear flag', async () => {
    await api.do('launch_clear_flags', { user_id: a.id });
    toast(`${a.name} can start again`, 'good');
  });
  const r = h('div', { class: 'alt no-pick' }, name, status, buttons(step(-1), step(1), last, clear));
  r._status = status;
  r._clear = clear;
  r._last = last;
  return r;
}

export default {
  build() {
    el.pause = button('Pause', async () => {
      const on = !el.paused;
      await api.do('launch_pause', { on });
      toast(on ? 'Alts paused: none start or restart until you resume' : 'Alts resumed', 'good');
    });
    el.state = h('span', { class: 'hp' });
    el.list = h('div', { class: 'alts' });
    const order = card({ cls: 'alts-card' },
      h('div', { class: 'head' }, h('h2', { class: 'h', text: 'Launch order' }), buttons(el.pause)),
      h('p', { class: 'hp', text: 'Main first, then priority +3 to −3. Flagged alts are skipped until you clear them' }),
      el.state, el.list);

    const launch = card({ title: 'Launching' },
      toggle('multi_gate', 'Wait for each to join', 'The next alt starts once the last one is in the server',
        below('multi_gate', h('div', { class: 'line' }, 'at most',
          number('multi_gate_s', { width: 64, label: 'Most seconds to wait' }), 's'))),
      row('Wait before the first', 'Seconds before the first alt starts',
        number('multi_first_s', { width: 64, label: 'Seconds before the first alt' })),
      row('Join time limit', 'Seconds an alt may take to get into the server before it is started again',
        number('multi_join_s', { width: 64, label: 'Seconds to get in' })),
      toggle('multi_one_server', 'One alt per public server',
        'With a public game link, an alt that lands in a server another alt is in is started again. Off for private servers'));

    const idle = card({ title: 'Stuck alts' },
      row('Quiet log', 'Restart an alt whose log has not moved for this many seconds, 0 for off. '
        + 'Careful: a quiet alt can still be fine', number('multi_offline_s', { width: 64, label: 'Quiet seconds' })),
      row('No game status', 'Restart an alt that joined but shows no game status for this many seconds, 0 for off',
        number('multi_inactive_s', { width: 64, label: 'Seconds without status' })),
      row('Main menu', 'Restart an alt that sits in the main menu this many minutes, 0 for off. '
        + 'Only for alts that leave the menu by themselves', number('multi_menu_min', { width: 64, label: 'Minutes in the menu' })),
      row('Captcha flag', 'Flag an alt that fails to get in this many times in a row, 0 for never',
        number('multi_cap_limit', { width: 64, label: 'Failed starts before a flag' })));

    el.close = h('span', { class: 'hp' });
    const close = card({ title: 'Close timer' },
      row('Close alts after', 'Hours from Start, then the alts close and pause. 0 for never',
        number('multi_close_h', { width: 64, label: 'Hours before closing' })),
      row('Warn before', 'Minutes before closing to post a warning', number('multi_close_warn_min', { width: 64, label: 'Warning minutes' })),
      row('Ping', 'Discord user ID to ping on the warning and the close',
        text('multi_close_ping', { width: 200, label: 'Discord user ID', mono: true })),
      el.close);

    const tidy = card({ title: 'Clean up' },
      row('Leftover alt windows', 'Closes alt clients this app opened but no longer tracks', button('Close', async () => {
        const n = await api.do('launch_orphans');
        toast(n ? `Closed ${n} leftover alt${n > 1 ? 's' : ''}` : 'No leftover alt found', 'good');
      })),
      row('Close all Roblox', 'Every Roblox window on this PC user, your main account too. Alts pause', button('Close all', async () => {
        if (!await ask('Close all Roblox', 'Close every Roblox window, your main account too? Alts stay paused until you resume.', 'Close all')) return;
        const n = await api.do('launch_close_all');
        toast(`Closed ${n} Roblox process${n === 1 ? '' : 'es'}`, 'good');
      })));
    return [order, launch, idle, close, tidy];
  },

  tick(s) {
    const L = s.live;
    if (!el.list) return;
    el.paused = !!L.launch_paused;
    el.pause.textContent = el.paused ? 'Resume' : 'Pause';
    el.state.textContent = el.paused ? 'Paused: no alt starts or restarts' : '';
    el.close.textContent = L.launch_close_in == null ? '' : `Alts close in ${left(L.launch_close_in)}`;
    el.rows = L.launch_rows || [];
    enterList(el.list, el.rows.length ? el.rows : [null], a => a ? a.id + '\n' + a.name : '', a => a ? altRow(a)
      : h('p', { class: 'empty', text: 'No alts yet' }));
    for (const r of el.list.children) {
      const a = el.rows.find(x => x.id + '\n' + x.name === r._key);
      if (!a) continue;
      const p = a.priority > 0 ? '+' + a.priority : String(a.priority);
      const now = [cap(a.state), 'priority ' + p, a.last ? 'starts last once' : '',
        a.streak ? `${a.streak} failed start${a.streak > 1 ? 's' : ''}` : ''].filter(Boolean).join('   ');
      if (r._status.textContent !== now) r._status.textContent = now;
      r._clear.hidden = !a.flag;
      r._last.textContent = a.last ? 'Not last' : 'Last once';
      r.classList.toggle('off', a.flag);
    }
  },
};
