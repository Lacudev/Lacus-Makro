// Macro and core settings card. ask() and below() are shared with the Accounts page.
import { h, card, row, toggle, switchEl, text, select, when, sub, button, kbd, roll, enter, swap, api, toast, modal, S, META } from '../app.js';
import { calibrator } from '../calibrate.js';

const LO = 0.4, HI = 4.0;
const MARKS = [[0.4, 'Potato'], [1.0, ''], [1.4, ''], [4.0, 'Max']];
let el = {};

export const cap = s => s ? s[0].toUpperCase() + s.slice(1) : s;

export function ask(title, body, yes = 'OK', no = 'Cancel') {   // native modal, Cancel has focus
  return new Promise(done => {
    const d = h('dialog', { class: 'mm-ask', 'aria-label': title },
      h('h2', { text: title }), h('p', { text: body }),
      h('div', { class: 'btns' },
        h('button', { class: 'b2', type: 'button', text: no, onclick: () => d.close('') }),
        h('button', { class: 'b2 yes', type: 'button', text: yes, onclick: () => d.close('yes') })));
    d.addEventListener('close', () => { d.remove(); done(d.returnValue === 'yes'); });
    document.body.append(d);
    d.showModal();
    enter(d, 8);
  });
}

export function below(key, ...kids) {    // a sub(...) block under a row's hint, shown while `key` is on
  const w = when(key, ...kids);
  w.classList.add('sub', 'below');
  return w;
}

function quality() {
  const s = select('clip_quality', { label: 'Clip quality' });
  const box = h('span', {}, s);
  box.addEventListener('change', async e => {     // capture: runs before the select's own commit
    const q = s.value;
    if (!(S.live.clip_big || []).includes(q)) return;
    e.stopPropagation();
    const first = META.settings.clip_quality.choices[0][0];
    const ok = await ask('Clip quality', 'Clips above 1080p can use a lot more of your PC: up to 2 GB of memory at 4K and ' +
      'more CPU, which can slow Roblox and the macro down on weaker PCs.\n\nThey are never bigger than your Roblox ' +
      `window, so this only helps on a 1440p or 4K screen.\n\nUse ${q}?`, `Use ${q}`, `Keep ${first}`);
    try { s.value = await api.set('clip_quality', ok ? q : first); }
    catch (err) { toast(cap(err.message), 'bad', 5000); s.value = S.settings.clip_quality; }
  }, true);
  return box;
}

function keysBox() {
  el.keys = h('button', { class: 'b2 keys-b', type: 'button', title: 'Click, then press your clip key' });
  el.keys.addEventListener('click', async () => {
    try { await api.do('clip_keys_capture'); } catch (e) { toast(cap(e.message), 'bad', 5000); }
  });
  return el.keys;
}

function speedRow() {
  const r = h('input', { class: 'range', type: 'range', min: LO, max: HI, step: 0.1, 'aria-label': 'PC speed' });
  const out = h('output', { class: 'speed n' });
  const paint = () => {
    r.style.setProperty('--k', (r.value - LO) / (HI - LO));
    roll(out, Number(r.value).toFixed(1) + 'x');
  };
  r.addEventListener('input', paint);
  r.addEventListener('change', async () => {
    el.speedBusy = true;
    try { r.value = await api.set('pc_speed', Number(r.value)); }
    catch (e) { toast(cap(e.message), 'bad', 5000); r.value = S.settings.pc_speed; }
    el.speedBusy = false;
    paint();
  });
  const marks = h('div', { class: 'marks', 'aria-hidden': 'true' }, MARKS.map(([v, l]) =>
    h('span', { class: l ? 'mk named' : 'mk', style: `--at:${(v - LO) / (HI - LO)}`, text: l })));
  el.speed = r;
  el.paint = paint;
  return sub(h('div', { class: 'slide' }, r, marks), out);
}

function profiles() {
  const pick = h('select', { class: 'in', 'aria-label': 'Profile' });
  const fill = list => {
    const was = pick.value;
    pick.replaceChildren(...(list.length ? list.map(n => h('option', { value: n, text: n }))
      : [h('option', { value: '', text: 'No profiles yet' })]));
    if (list.includes(was)) pick.value = was;
  };
  const go = async (act, args) => {
    try { return await api.do(act, args); } catch (e) { toast(cap(e.message), 'bad', 5000); return null; }
  };
  const saveAs = async () => {
    const name = await modal({ title: 'Save profile', text: 'Saves every setting except webhooks, server link, accounts and PC speed',
      field: { value: pick.value || '' }, buttons: [['Cancel', null], ['Save', true]], safe: null });
    if (!name) return;
    const list = await go('profiles.save', { name });
    if (list) { fill(list); pick.value = name.trim(); toast(`Saved ${name.trim()}`); }
  };
  const load = async () => {
    if (!pick.value) return;
    const got = await go('profiles.load', { name: pick.value });
    if (got) toast(got.skipped.length ? `Loaded ${pick.value}, kept ${got.skipped.length} that no longer fit`
      : `Loaded ${pick.value}`, got.skipped.length ? 'bad' : '', 4000);
  };
  const del = async () => {
    if (!pick.value || !await ask('Delete profile', `Delete ${pick.value}? Your current settings stay as they are.`,
      'Delete')) return;
    const list = await go('profiles.delete', { name: pick.value });
    if (list) fill(list);
  };
  go('profiles.names').then(list => list && fill(list));
  const preset = name => button(name, async () => {
    const got = await go('profiles.preset', { name });
    if (got) toast(`${name} switches set`);
  });
  return card({ title: 'Profiles', cls: 'wide' },
    row('Quick switch', 'Idle turns everything off except Anti-AFK, so you are never kicked for being away (it plays nothing). ' +
      'Fishing or Eden keeps Anti-AFK, reconnect and merchant detection on and turns that one on and the other off',
      sub(h('div', { class: 'line' }, preset('Idle'), preset('Fishing'), preset('Eden')))),
    row('Profile', 'Keep a set of settings for each way you run it, like Idle, Fishing or Eden',
      sub(h('div', { class: 'line' }, pick, button('Load', load), button('Save as', saveAs), button('Delete', del)))));
}

export default {
  render(root) {
    root.classList.add('cols', 'mm');
    el.equipHint = h('span', { class: 'note', 'aria-live': 'polite' });

    const stay = card({ title: 'Staying in the game' },
      toggle('anti_afk', 'Anti-AFK', "Jumps every 5 minutes so you don't get kicked"),
      toggle('auto_reconnect', 'Auto reconnect', 'Rejoins your private server after a disconnect',
        button('Set Play', () => calibrator('play'), { title: 'Show it where the Play button is' })),
      toggle('rejoin_browser', 'Rejoin through browser', "Use this if the Roblox link won't open the game"),
      row('Buttons', 'Only needed if a click misses', button('Calibrator', () => calibrator())));

    const auras = card({ title: 'Auras' },
      toggle('equip_on', 'Keep an aura equipped', 'Puts it back on after every roll',
        below('equip_on', h('div', { class: 'line' },
          text('equip_aura', { width: 200, label: 'Aura to keep on', placeholder: 'Aura name' }), el.equipHint))),
      toggle('clip_on', 'Clip rare auras', 'Saves a clip when you roll one',
        below('clip_on',
          h('div', { class: 'line' },
            h('span', { class: 'grp' }, 'from 1 in', text('clip_min', { width: 124, mono: true, label: 'Rarest first clipped' })),
            h('span', { class: 'grp' }, 'quality', quality())),
          h('div', { class: 'line' },
            h('label', { class: 'grp' }, switchEl('clip_key_on', 'Use my recorder'), 'Use my recorder'), keysBox()),
          h('span', { class: 'note', text: 'Click the key box then press your clip key' })),
        button('Clips', 'open_folder', { args: { what: 'clips' } })));

    const more = card({ title: 'Speed', cls: 'wide' },
      row('PC speed', 'Normal is 1.0x, Fast 1.4x. Slide left if your PC lags: slower mouse, longer waits. ' +
        'Past Fast only the mouse gets quicker', speedRow()));

    el.upd = h('span', { class: 'hp', 'aria-live': 'polite' });
    const updates = card({ title: 'Updates' },
      toggle('auto_update', 'Update by itself', 'Looks for a new version on GitHub, installs it and opens again. Never while the macro runs'),
      row('New version', el.upd, button('Check now', 'update.check'), button('GitHub', 'open_link', { args: { to: 'github' } })));
    const look = card({ title: 'Look and first start' },
      toggle('ui_motion', 'Animations', 'Turn off on a weak PC. They already rest while the macro runs'),
      row('Quick setup', 'Server link, webhook and what it should do, step by step',
        button('Open', async () => (await import('../intro.js')).again(false)),
        button('Play the opening', async () => (await import('../intro.js')).again(true))),
      row('Settings folder', 'Your settings have their own folder in AppData', button('Open folder', 'open_folder', { args: { what: 'settings' } })));

    root.append(stay, auras, more, profiles(), updates, look);
  },

  tick(s) {
    const L = s.live;
    const news = L.update?.text || (s.settings.auto_update ? 'Looked for when Lacus Makro opens' : '');
    if (el.upd.textContent !== news) el.upd.textContent = news;
    const keys = L.clip_capturing ? 'press it now…' : s.settings.clip_keys || '';
    if (el.keys._was !== keys) {
      const fill = () => el.keys.replaceChildren(...(L.clip_capturing ? [keys]
        : keys.split('+').map(k => kbd(k.trim()))));
      el.keys._was === undefined ? fill() : swap(el.keys, fill);
      el.keys._was = keys;
    }
    if (el.equipHint.textContent !== (L.equip_hint || '')) el.equipHint.textContent = L.equip_hint || '';
    el.equipHint.classList.toggle('bad', !!L.equip_bad);
    if (!el.speedBusy && !el.speed.matches(':active') && s.settings.pc_speed != null
        && Number(el.speed.value) !== s.settings.pc_speed) {
      el.speed.value = s.settings.pc_speed;
      el.paint();
    } else if (!el.speed._painted) { el.paint(); }
    el.speed._painted = true;
  },
};
