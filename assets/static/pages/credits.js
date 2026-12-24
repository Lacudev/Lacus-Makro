// Credits: who made Lacus Makro, who tests it, and who made MMacro, which it is a fork of.
import { h, card, api, toast } from '../app.js';
import { burst, star } from '../fx.js';

const link = to => api.do('open_link', { to }).catch(e => toast(e.message, 'bad', 5000));
const picture = (p, size) => h('img', { src: p.picture, alt: '', width: size, height: size });

function big(p) {
  const pic = h('div', { class: 'cr-pic' }, picture(p, 132), star(30, 'right:-12px;top:-10px'), star(16, 'left:-8px;bottom:6px'));
  pic.addEventListener('click', () => burst(pic, 14, 110));
  return h('div', { class: 'cr-hero' }, pic, h('div', {}, h('p', { class: 'cr-name', text: p.name }), h('p', { class: 'cr-what', text: p.what })));
}

function tester(p) {
  return h('div', { class: 'cr-tester' }, picture(p, 64), h('span', { class: 'cr-name', text: p.name }));
}

function small(p) {
  const kids = [picture(p, 34), h('span', {}, h('b', { text: p.name }), h('span', { text: p.what }))];
  return p.link ? h('button', { class: 'cr-small', type: 'button', title: 'Their Discord server', onclick: () => link(p.link) }, kids)
    : h('div', { class: 'cr-small' }, kids);
}

export default {
  async render(root) {
    const box = card({ cls: 'pad cr' });
    root.append(box);
    let c;
    try { c = await api.do('credits'); } catch (e) { box.append(h('p', { class: 'empty', text: 'Could not load the credits: ' + e.message })); return; }
    box.append(big(c.maker),
      h('section', {}, h('h2', { class: 'cr-part', text: 'Testers' }), h('div', { class: 'cr-row' }, c.testers.map(tester))),
      h('section', {}, h('h2', { class: 'cr-part', text: 'Built on MMacro' }), h('div', { class: 'cr-row' }, c.original.map(small)),
        h('p', { class: 'hp cr-note' }, 'A changed version of MMacro, rewritten in Rust. Free software under the GNU GPL 3.0, the Legacy account parts under the GNU AGPL 3.0. ',
          h('button', { class: 'cr-link', type: 'button', text: 'The original on GitHub', onclick: () => link('original') }))));
  },
};
