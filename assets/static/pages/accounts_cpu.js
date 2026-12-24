// Accounts page part: multi_cpu. Alt windows paused part of the time to save CPU.
import { h, card, row, toggle, number, chips, sub } from '../app.js';
import { below } from './macro.js';

let el = {};

export default {
  build() {
    el.status = h('span', { class: 'hp' });
    return [card({ title: 'CPU limit' },
      toggle('multi_cpu_on', 'Limit alt CPU', 'Pauses alt windows for part of every tenth of a second. Your main account is never paused',
        below('multi_cpu_on', el.status)),
      row('In a server', 'Percent of the time an alt in a server is paused',
        number('multi_cpu_game_pct', { width: 64, label: 'Percent paused in a server' })),
      row('On the menu', 'Percent of the time an alt on the menu or still joining is paused',
        number('multi_cpu_menu_pct', { width: 64, label: 'Percent paused on the menu' })),
      row('Lowest FPS', 'Pausing never takes a 60 FPS window below this, 0 for no floor',
        number('multi_cpu_min_fps', { width: 64, label: 'Lowest FPS' })),
      toggle('multi_cpu_wait_name', 'Wait for sign-in', "An alt runs free until its name shows in its Roblox log"),
      toggle('multi_cpu_hold_biome', 'Full speed in biomes', 'An alt runs free while its server has any biome but Normal'),
      toggle('multi_cpu_hold_merchant', 'Full speed for merchants', 'An alt runs free for 3 minutes after a merchant shows up in its server'),
      row('Never limit', 'These alts always run at full speed', sub(chips('multi_cpu_exempt', { label: 'Never limit' }))),
      toggle('multi_cpu_edge', 'Close web helpers', 'Closes the Edge WebView2 helpers an alt window starts while it is in a server. Nothing else is touched'))];
  },
  tick(s) {
    el.status.textContent = s.live.cpu_status || '';
  },
};
