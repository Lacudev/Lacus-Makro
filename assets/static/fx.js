// The look's moving parts: a drifting backdrop, the slash that ends the opening, sparks from switches and Start.
// Only transform and opacity move, and all of it rests while the macro runs or the window is not looked at.
import { h, animate, quiet, S } from './app.js';

const STAR = '<path d="M10 0C10.6 6.6 13.4 9.4 20 10 13.4 10.6 10.6 13.4 10 20 9.4 13.4 6.6 10.6 0 10 6.6 9.4 9.4 6.6 10 0z" fill="currentColor"/>';

export function star(size, style = '', cls = '') {
  const s = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  s.setAttribute('viewBox', '0 0 20 20');
  s.setAttribute('class', 'star ' + cls);
  s.setAttribute('aria-hidden', 'true');
  s.style.cssText = `width:${size}px;height:${size}px;${style}`;
  s.innerHTML = STAR;
  return s;
}

function backdrop() {
  const box = h('div', { class: 'fx', 'aria-hidden': 'true' });
  box.innerHTML = `
    <svg class="fx-swirl a" viewBox="0 0 600 600" fill="none"><path d="M40 330C60 120 330 20 520 150 360 90 150 150 90 340z"/><path d="M560 260C590 430 420 590 220 540 390 540 520 430 530 250z"/></svg>
    <svg class="fx-swirl b" viewBox="0 0 600 600" fill="none"><path d="M300 20L580 300 300 580 20 300z"/><path d="M300 90L510 300 300 510 90 300z"/></svg>`;
  for (const [x, y, s, d] of [[12, 18, 18, 0], [88, 12, 26, 1.4], [72, 64, 14, 2.6], [30, 84, 20, 3.5], [94, 88, 12, .8]])
    box.append(star(s, `left:${x}%;top:${y}%;animation-delay:-${d}s`));
  document.getElementById('main').before(box);
}

export function slash() {                       // two lime cuts across the page, after the opening
  const main = document.getElementById('main');
  if (!main || quiet()) return;
  const r = main.getBoundingClientRect();
  const box = h('div', { class: 'cut', 'aria-hidden': 'true', style: `left:${r.left}px;width:${r.width}px` }, h('i'), h('i'));
  document.body.append(box);
  [...box.children].forEach((bar, i) => {
    const a = animate(bar, [{ transform: 'translateX(-140%) skewX(-24deg)' }, { transform: 'translateX(620%) skewX(-24deg)' }],
      { duration: 420, delay: i * 70, easing: 'cubic-bezier(.5, 0, .2, 1)', fill: 'both' });
    if (i && a) a.onfinish = () => box.remove();
  });
}

export function burst(at, n = 7, reach = 34) {   // sparks fly off a spot
  if (quiet()) return;
  const r = at.getBoundingClientRect(), x = r.left + r.width / 2, y = r.top + r.height / 2;
  for (let i = 0; i < n; i++) {
    const t = (i / n) * Math.PI * 2 + Math.random(), d = reach * (.6 + Math.random() * .6), s = 7 + Math.random() * 8;
    const el = star(s, `left:${x - s / 2}px;top:${y - s / 2}px`, 'spark');
    document.body.append(el);
    const a = animate(el, [{ transform: 'scale(.2)', opacity: 1 },
      { transform: `translate(${Math.cos(t) * d}px, ${Math.sin(t) * d}px) scale(1) rotate(90deg)`, opacity: 1, offset: .6 },
      { transform: `translate(${Math.cos(t) * d * 1.25}px, ${Math.sin(t) * d * 1.25}px) scale(0) rotate(180deg)`, opacity: 0 }],
    { duration: 480 + Math.random() * 160 });
    if (a) a.onfinish = () => el.remove(); else el.remove();
  }
}

export function mood(s) {
  document.body.classList.toggle('no-fx', quiet());
  document.body.classList.toggle('calm', !!s.live.running || document.hidden || !document.hasFocus());
}

addEventListener('change', e => { if (e.target.matches?.('.sw') && e.target.checked) burst(e.target); }, true);
addEventListener('click', e => { const b = e.target.closest?.('.b1'); if (b) burst(b, 12, 90); }, true);
addEventListener('focus', () => mood(S));
addEventListener('blur', () => mood(S));
if (document.getElementById('main')) backdrop(); else addEventListener('DOMContentLoaded', backdrop);
