// Accounts page part: multi_actions. Rows of clicks, keys, text and waits run on alt windows on a timer.
import { h, card, row, toggle, select, button, buttons, api, toast, modal, S } from '../app.js';
import { ask, cap } from './macro.js';

let el = {}, draft = [], dirty = false, saved = '';

const KINDS = [['click', 'Click'], ['key', 'Key'], ['type', 'Type'], ['wait', 'Wait']];
const NEW_STEP = { click: { x: 0.5, y: 0.5 }, key: { key: 'e', ms: 50 }, type: { text: '' }, wait: { ms: 500 } };
const list = s => s.split(',').map(x => x.trim()).filter(Boolean);
const num = v => v.trim() === '' ? null : Number(v);

function field(value, set, { width = 70, label, place } = {}) {
  const el = h('input', { class: 'in', type: 'text', spellcheck: 'false', autocomplete: 'off', 'aria-label': label,
    placeholder: place, style: `width:${width}px;text-align:left` });
  el.value = value ?? '';
  el.addEventListener('input', () => { set(el.value); dirty = true; });
  return el;
}

async function picked(fill) {           // pointer spot 3 s from now, in the window under it
  const t0 = Date.now();
  await api.do('act_pick');
  toast('Point at the spot in the alt window: read in 3 s', '', 3000);
  setTimeout(() => {
    const p = S.live.act_pick || {};
    if (!p.at || p.at * 1000 < t0 || p.x == null) { toast('Nothing read: point inside a window', 'bad', 4000); return; }
    fill(p);
    dirty = true;
    draw();
    toast(`x ${p.x}  y ${p.y}  ${p.colour}`, 'good');
  }, 3600);
}

function stepEl(r, s, i) {
  const set = k => v => { s[k] = k === 'text' || k === 'key' ? v : num(v); };
  const kind = h('select', { class: 'in', 'aria-label': 'Step' }, KINDS.map(([v, l]) => h('option', { value: v, text: l })));
  kind.value = s.do;
  kind.addEventListener('change', () => { r.steps[i] = { do: kind.value, ...NEW_STEP[kind.value] }; dirty = true; draw(); });
  const parts = {
    click: () => [field(s.x, set('x'), { width: 60, label: 'x', place: 'x 0-1' }), field(s.y, set('y'), { width: 60, label: 'y', place: 'y 0-1' }),
      button('Pick', () => picked(p => { s.x = p.x; s.y = p.y; }), { title: 'Point at it within 3 s' })],
    key: () => [field(s.key, set('key'), { width: 90, label: 'Key', place: 'e, enter, space' }), field(s.ms, set('ms'), { width: 60, label: 'Hold ms' }), 'ms'],
    type: () => [field(s.text, set('text'), { width: 200, label: 'Text' })],
    wait: () => [field(s.ms, set('ms'), { width: 70, label: 'Wait ms' }), 'ms'],
  }[s.do]();
  return h('div', { class: 'line' }, kind, ...parts,
    button('Remove', () => { r.steps.splice(i, 1); dirty = true; draw(); }));
}

function rowEl(r, i) {
  const on = h('input', { class: 'sw', type: 'checkbox', 'aria-label': 'Row on' });
  on.checked = !!r.on;
  on.addEventListener('change', () => { r.on = on.checked; dirty = true; });
  const pxOn = h('input', { class: 'sw', type: 'checkbox', 'aria-label': 'Pixel check' });
  pxOn.checked = !!r.pixel;
  pxOn.addEventListener('change', () => { r.pixel = pxOn.checked ? { x: 0.5, y: 0.5, colour: '#ffffff', tol: 20 } : null; dirty = true; draw(); });
  const px = r.pixel;
  const pxSet = k => v => { px[k] = k === 'colour' ? v : num(v); };
  const last = h('span', { class: 'hp', text: (S.live.act_last || {})[r.name] || '' });
  last.dataset.name = r.name;
  return card({ cls: 'pad' },
    h('div', { class: 'line' }, field(r.name, v => { r.name = v; }, { width: 160, label: 'Row name' }), on, last),
    row('Alts', 'Names, comma between. Empty for every alt',
      field(r.accounts === 'all' ? '' : r.accounts.join(', '), v => { r.accounts = list(v).length ? list(v) : 'all'; }, { width: 220, label: 'Alts' })),
    row('Every', 'Minutes between runs on each alt', field(r.every, v => { r.every = num(v); }, { width: 60, label: 'Minutes' })),
    row('Only in biomes', 'Empty for any biome', field(r.biomes.join(', '), v => { r.biomes = list(v); }, { width: 220, label: 'Only in biomes', place: 'Glitched, Dreamspace' })),
    row('Not in biomes', 'Never runs in these', field(r.not_biomes.join(', '), v => { r.not_biomes = list(v); }, { width: 220, label: 'Not in biomes' })),
    row('Pixel check', 'Runs only if this spot has this colour', pxOn),
    px ? h('div', { class: 'line' }, field(px.x, pxSet('x'), { width: 60, label: 'x', place: 'x 0-1' }), field(px.y, pxSet('y'), { width: 60, label: 'y', place: 'y 0-1' }),
      field(px.colour, pxSet('colour'), { width: 80, label: 'Colour', place: '#rrggbb' }), field(px.tol, pxSet('tol'), { width: 50, label: 'Tolerance' }),
      button('Pick', () => picked(p => { px.x = p.x; px.y = p.y; px.colour = p.colour; }), { title: 'Point at it within 3 s' })) : null,
    h('div', {}, r.steps.map((s, j) => stepEl(r, s, j))),
    buttons(button('Add step', () => { r.steps.push({ do: 'click', ...NEW_STEP.click }); dirty = true; draw(); }),
      button('Test once', async () => { if (await save()) toast(await api.do('act_test', { name: r.name.trim() }), 'good'); },
        { title: 'Saves, then runs it now on its alts' }),
      button('Remove row', async () => {
        if (await ask('Remove row', `Remove ${r.name || 'this row'}?`, 'Remove')) { draft.splice(i, 1); dirty = true; draw(); }
      })));
}

function draw() {
  el.rows.replaceChildren(...(draft.length ? draft.map(rowEl) : [h('p', { class: 'empty', text: 'No rows yet' })]));
}

async function save() {
  try {
    await api.set('multi_actions', draft);
    dirty = false;
    return true;
  } catch (e) { toast(cap(e.message), 'bad', 6000); return false; }
}

function load(rows) {
  saved = JSON.stringify(rows || []);
  draft = JSON.parse(saved);
  dirty = false;
  draw();
}

export default {
  build() {
    el.rows = h('div', {});
    el.pause = button('Pause', async () => toast((await api.do('act_pause')) ? 'Actions paused' : 'Actions on', 'good'));
    el.preset = h('select', { class: 'in', 'aria-label': 'Preset' });
    const presetName = () => el.preset.value;
    const presets = buttons(el.preset,
      button('Load', async () => {
        if (!presetName()) return;
        if (dirty && !await ask('Load preset', 'Unsaved changes are lost.', 'Load')) return;
        await api.do('act_preset_load', { name: presetName() });
        dirty = false;
      }),
      button('Save as', async () => {
        const name = await modal({ title: 'Save as preset', text: 'A name for every row as it is now', field: { value: presetName() },
          safe: null, buttons: [['Cancel', null], ['Save', true]] });
        if (typeof name !== 'string' || !name.trim() || !await save()) return;
        await api.do('act_preset_save', { name: name.trim() });
        toast('Saved as ' + name.trim(), 'good');
      }),
      button('Delete', async () => {
        if (presetName() && await ask('Delete preset', `Delete ${presetName()}?`, 'Delete'))
          await api.do('act_preset_delete', { name: presetName() });
      }));
    load(S.settings.multi_actions);
    return [card({ title: 'Actions' },
      toggle('multi_actions_on', 'Actions', "Clicks, keys and text on alt windows on a timer, only while your main account rests. "
        + "Lacus Makro's own input waits while a row runs; your mouse is not locked, so leave it still"),
      row('Pause key', 'Pauses every row, press it again to go on', select('multi_actions_key', { label: 'Pause key' }), el.pause),
      row('Presets', 'Save or load every row at once', presets),
      el.rows,
      buttons(button('Add row', () => {
        draft.push({ name: 'Row ' + (draft.length + 1), on: false, accounts: 'all', every: 10, biomes: [], not_biomes: [], pixel: null,
          steps: [{ do: 'key', ...NEW_STEP.key }] });
        dirty = true;
        draw();
      }), button('Save', async () => { if (await save()) toast('Rows saved', 'good'); }, { kind: 'b2 yes' })))];
  },
  tick(s) {
    const L = s.live;
    el.pause.textContent = L.act_paused ? 'Go on' : 'Pause';
    const names = (L.act_presets || []).join('\n');
    if (el.preset._was !== names) {
      const keep = el.preset.value;
      el.preset.replaceChildren(...(L.act_presets || []).map(n => h('option', { value: n, text: n })));
      if ((L.act_presets || []).includes(keep)) el.preset.value = keep;
      el.preset._was = names;
    }
    const now = JSON.stringify(s.settings.multi_actions || []);
    if (now !== saved && !dirty) load(s.settings.multi_actions);
    else if (now !== saved) saved = now;
    for (const t of el.rows.querySelectorAll('[data-name]')) t.textContent = (L.act_last || {})[t.dataset.name] || '';
  },
};
