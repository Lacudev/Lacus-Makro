// Accounts page part: multi_sol. build() returns cards to add; tick(s) updates them.
import { h, card, toggle, chips } from '../app.js';
import { below } from './macro.js';

let el = {};

export default {
  build() {
    el.items = h('p', { class: 'hp' });
    el.chat = h('p', { class: 'hp' });
    el.fish = h('p', { class: 'hp' });
    return [card({ cls: 'pad' }, h('h2', { class: 'h', style: 'margin-top:0', text: 'Alt items and chat' }),
      toggle('multi_sol_items', 'Auto SC + BR on alts',
        'Uses a Strange Controller and a Biome Randomizer in each alt window while your main account rests. Waits out the biomes you hold. Takes effect on the next start',
        below('multi_sol_items', h('p', { class: 'hp', text: 'Not on these alts' }),
          chips('multi_sol_skip', { label: 'Not on these alts' }), el.items)),
      toggle('multi_sol_chat', 'Merchants from alt chat',
        'Reads one alt window\'s chat every few seconds for a merchant arriving. Chat open, window not covered. Takes effect on the next start',
        below('multi_sol_chat', el.chat)),
      toggle('multi_fish', 'Alts fish too',
        'While your main account fishes, each alt in a server fishes and sells as well. After Start every account walks to the spot in turn, then all start fishing together; every window gets a quick look in turn and the one with a bite is reeled. Tile the windows so none covers another, each at least 600 tall. Takes effect on the next start',
        below('multi_fish', h('p', { class: 'hp', text: 'Alts with VIP (the rest walk at the slower no-VIP speed)' }),
          chips('multi_fish_vip', { label: 'Alts with VIP' }), el.fish)))];
  },
  tick(s) {
    const L = s.live;
    el.fish.textContent = L.sol_fish || '';
    el.items.textContent = [L.sol_items && 'Last: ' + L.sol_items, L.sol_due].filter(Boolean).join('   ');
    el.chat.textContent = L.sol_chat ? 'Last read: ' + L.sol_chat : '';
  },
};
