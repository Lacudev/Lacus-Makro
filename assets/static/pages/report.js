// Report a bug: the player's words plus logs and settings (links, passwords and account names taken out), sent to the maker.
import { h, card, row, sub, api, toast } from '../app.js';

let said, what, send, who, whoRow;

export default {
  render(root) {
    const wrong = h('textarea', { class: 'in rp-box', rows: 5, maxlength: 4000, 'aria-label': 'What went wrong',
      placeholder: 'It kept clicking the shop and never sold. It started after about an hour.' });
    who = h('input', { class: 'in', maxlength: 60, spellcheck: 'false', autocomplete: 'off', 'aria-label': 'Your Discord name', style: 'width:220px;text-align:left' });
    said = h('p', { class: 'hp rp-said', 'aria-live': 'polite' });
    what = h('p', { class: 'hp rp-what' });
    send = h('button', { class: 'b1', type: 'button', text: 'Send report', disabled: true, title: 'Write at least 20 characters first' });
    const ready = () => { send.disabled = wrong.value.trim().length < 20; };
    wrong.addEventListener('input', ready);
    send.addEventListener('click', async () => {
      send.disabled = true;
      try {
        const r = await api.do('report.make', { wrong: wrong.value, who: who.value });
        said.textContent = r.text;
        wrong.value = '';
      } catch (e) { toast(e.message, 'bad', 5000); }
      finally { ready(); }
    });
    whoRow = row('Your Discord name', 'Optional, so we can ask you something about it', who);
    root.append(card({ title: 'Report a bug', cls: 'pad' },
      row('What went wrong?', 'What you saw, what you expected instead, and when it started', sub(wrong)),
      whoRow, what, h('div', { class: 'btns' }, send), said));
  },
  tick(S) {
    const r = S.live.report;
    if (!r) return;
    if (r.text && said.textContent !== r.text) said.textContent = r.text;
    const parts = 'your version, screen size and scale, logs and settings. Links, passwords, webhooks and account names are taken out. ';
    const text = r.online ? 'Sends your text to the maker of Lacus Makro on Discord, with ' + parts + 'A copy stays on this PC.'
      : 'Saves a zip on this PC with ' + parts + 'Nothing is sent: you pass the file on yourself.';
    if (what.textContent !== text) what.textContent = text;
    const label = r.online ? 'Send report' : 'Save report';
    if (send.textContent !== label) send.textContent = label;
    whoRow.hidden = !r.online;
  },
};
