// Report a bug: the player's words plus logs and settings (links and passwords taken out), saved as a zip on this PC.
import { h, card, row, sub, api, toast } from '../app.js';

let said;

export default {
  render(root) {
    const wrong = h('textarea', { class: 'in rp-box', rows: 5, maxlength: 4000, 'aria-label': 'What went wrong',
      placeholder: 'It kept clicking the shop and never sold. It started after about an hour.' });
    said = h('p', { class: 'hp rp-said', 'aria-live': 'polite' });
    const send = h('button', { class: 'b1', type: 'button', text: 'Save report', disabled: true, title: 'Write at least 20 characters first' });
    const ready = () => { send.disabled = wrong.value.trim().length < 20; };
    wrong.addEventListener('input', ready);
    send.addEventListener('click', async () => {
      send.disabled = true;
      try {
        const r = await api.do('report.make', { wrong: wrong.value });
        said.textContent = r.text;
        wrong.value = '';
      } catch (e) { toast(e.message, 'bad', 5000); }
      finally { ready(); }
    });
    root.append(card({ title: 'Report a bug', cls: 'pad' },
      row('What went wrong?', 'What you saw, what you expected instead, and when it started', sub(wrong)),
      h('p', { class: 'hp rp-what', text: 'Saves a zip on this PC with your version, screen size and scale, logs and settings. ' +
        'Links, passwords and webhooks are taken out. Nothing is sent: you pass the file on yourself.' }),
      h('div', { class: 'btns' }, send), said));
  },
  tick(S) {
    const r = S.live.report;
    if (r && r.text && said.textContent !== r.text) said.textContent = r.text;
  },
};
