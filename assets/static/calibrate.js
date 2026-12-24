// The calibrator: show it where a button is when a click misses. Opens over any page.
import { h, enter, api, toast, onState, S } from './app.js';

export async function calibrator(only = '') {
  let data = await api.do('calibration', { only });
  const body = h('div');
  const said = h('p', { class: 'hp', 'aria-live': 'polite' });
  const d = h('dialog', { class: 'mm-ask cal', 'aria-label': 'Calibrator' },
    h('h2', { text: 'Calibrator' }),
    h('p', { text: 'Press Set, then click that button in Roblox. Only needed if a click misses: Auto finds it by itself.' }),
    said, body,
    h('div', { class: 'btns' }, h('button', { class: 'b2', type: 'button', text: 'Close', onclick: () => d.close() })));
  const go = async (action, name) => {
    try { await api.do(action, { name }); } catch (e) { toast(e.message, 'bad', 5000); said.textContent = e.message; return; }
    said.textContent = '';
    if (action !== 'show_point') await load();
  };
  const small = (text, act, off) => h('button', { class: 'b2', type: 'button', text, disabled: off, onclick: act });
  const draw = () => {
    const now = S.live.calibrating;
    body.replaceChildren(...data.groups.flatMap(g => [g.title ? h('h3', { text: g.title }) : null, ...g.points.map(p =>
      h('div', { class: 'cal-row' + (now === p.name ? ' now' : '') }, h('span', { text: p.title }),
        h('span', { class: 'how', text: now === p.name ? 'Click it in Roblox (Esc cancels)' : p.set ? 'Set by you' : p.auto ? 'Auto' : 'Not set' }),
        small('Set', () => go('calibrate', p.name), !!now),
        small('Show', () => go('show_point', p.name)),
        small('Reset', () => go('reset_point', p.name), !p.set)))]).filter(Boolean));
  };
  const load = async () => { data = await api.do('calibration', { only }); draw(); };
  let was = S.live.calibrating;
  const stop = onState(() => {            // a click was taken, or given up on
    if (S.live.calibrating === was) return;
    was = S.live.calibrating;
    load().catch(() => { /* next time */ });
  });
  d.addEventListener('close', () => { stop(); d.remove(); });
  document.body.append(d);
  draw();
  d.showModal();
  enter(d, 8);
}
