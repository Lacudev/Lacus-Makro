// The first start: an anime opening made from the logo's own pieces, then the quick setup.
import { h, api, text, switchEl, button, toast, quiet, S } from './app.js';
import { slash, star } from './fx.js';
import { quickAdd } from './pages/hooks.js';

const wait = ms => new Promise(r => setTimeout(r, ms));
const at = (x, y) => `left:${x / 10.24}%;top:${y / 10.24}%;`;                       // the logo is 1024 wide
const piece = (src, x, y, w, cls) => h('img', { src: 'img/' + src, alt: '', class: 'op-pc ' + cls, style: at(x, y) + `width:${w / 10.24}%` });

function sheet() {
  return new Promise(done => {
    if (document.querySelector('link[href="intro.css"]')) return done();
    document.head.append(h('link', { rel: 'stylesheet', href: 'intro.css', onload: done, onerror: done }));
  });
}

// Speed lines and the fish's spray. One small canvas, stopped as soon as the opening ends.
function lines(canvas) {
  const c = canvas.getContext('2d');
  let on = true, power = 1, last = performance.now();
  const drops = [], rays = Array.from({ length: 70 }, () => ({ a: Math.random() * Math.PI * 2, r: Math.random(), v: .6 + Math.random() * 1.6, w: 1 + Math.random() * 3 }));
  const size = () => { canvas.width = innerWidth; canvas.height = innerHeight; };
  size();
  addEventListener('resize', size);
  const step = now => {
    if (!on) return;
    const dt = Math.min(.05, (now - last) / 1000), W = canvas.width, H = canvas.height, R = Math.hypot(W, H) / 2;
    last = now;
    c.clearRect(0, 0, W, H);
    if (power > .02) for (const l of rays) {
      l.r += l.v * dt * power * 1.4;
      if (l.r > 1.1) { l.r = .28 + Math.random() * .2; l.a = Math.random() * Math.PI * 2; }
      const a = l.r * R, b = Math.min(1.2, l.r + .16 * l.v * power) * R;
      c.strokeStyle = l.w > 3.2 ? `rgba(230,255,200,${.7 * power})` : `rgba(163,255,46,${.55 * power})`;
      c.lineWidth = l.w * l.r * 1.6;
      c.beginPath();
      c.moveTo(W / 2 + Math.cos(l.a) * a, H / 2 + Math.sin(l.a) * a);
      c.lineTo(W / 2 + Math.cos(l.a) * b, H / 2 + Math.sin(l.a) * b);
      c.stroke();
    }
    for (let i = drops.length - 1; i >= 0; i--) {
      const d = drops[i];
      d.t -= dt; d.x += d.vx * dt; d.y += d.vy * dt; d.vy += 900 * dt;
      if (d.t <= 0) { drops.splice(i, 1); continue; }
      c.fillStyle = d.lime ? `rgba(163,255,46,${d.t})` : `rgba(120,180,255,${d.t})`;
      c.beginPath();
      c.arc(d.x, d.y, d.s * d.t, 0, 7);
      c.fill();
    }
    requestAnimationFrame(step);
  };
  requestAnimationFrame(step);
  return {
    power: v => { power = v; },
    spray(el, n) {
      const r = el.getBoundingClientRect();
      for (let i = 0; i < n; i++) drops.push({ x: r.left + r.width * (.35 + Math.random() * .6), y: r.top + r.height * (.4 + Math.random() * .5),
        vx: 120 + Math.random() * 420, vy: -260 + Math.random() * 420, s: 3 + Math.random() * 7, t: .5 + Math.random() * .5, lime: Math.random() < .4 });
    },
    stop() { on = false; removeEventListener('resize', size); },
  };
}

const LINES = `<g class="op-line" fill="none" stroke="#a3ff2e" stroke-linecap="round">
  <path pathLength="1" stroke-width="12" d="M430 222L552 100 612 200"/><path pathLength="1" stroke-width="12" d="M250 640L72 596 150 490"/>
  <path pathLength="1" stroke-width="12" d="M490 880L543 944 628 852"/><path pathLength="1" stroke-width="12" d="M805 262L892 212 858 348"/>
  <path pathLength="1" stroke-width="22" d="M96 228C30 300 70 440 250 476"/><path pathLength="1" stroke-width="16" d="M190 420C230 250 480 180 690 262 830 316 920 420 890 560"/>
  <path pathLength="1" stroke-width="20" d="M122 760C20 860 130 925 300 912 520 900 640 832 824 833"/><path pathLength="1" stroke-width="4" d="M940 440C1040 640 960 860 720 1010"/>
</g>`;

function build() {
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  svg.setAttribute('viewBox', '0 0 1024 1024');
  svg.setAttribute('class', 'op-svg');
  svg.innerHTML = LINES;
  const el = {
    canvas: h('canvas', { class: 'op-canvas' }), svg,
    full: h('img', { src: 'img/logo.webp', alt: 'Lacus Macro', class: 'op-full' }),
    fish: piece('fish.webp', 163, 211, 748, 'op-fish'), one: piece('word1.webp', 130, 456, 640, 'op-word'), two: piece('word2.webp', 233, 655, 662, 'op-word'),
    stars: [star(200, 'left:9.8%;top:7.6%;width:20%;height:20%;'), star(80, 'left:73.4%;top:13.6%;width:8.4%;height:8.4%;'), star(100, 'left:67.4%;top:82.6%;width:9.6%;height:9.6%;')],
    flash: h('div', { class: 'op-flash' }), kana: h('div', { class: 'op-kana', 'aria-hidden': 'true' }, h('span', { text: 'ラクス' }), h('span', { text: 'マクロ' })),
    skip: h('button', { class: 'b2 op-skip', type: 'button', text: 'Skip' }),
  };
  el.stage = h('div', { class: 'op-stage' }, el.full, svg, el.fish, el.one, el.two, el.stars);
  el.root = h('div', { class: 'op', role: 'dialog', 'aria-label': 'Lacus Makro' }, el.canvas, el.kana, el.stage,
    h('div', { class: 'op-bar top' }), h('div', { class: 'op-bar low' }), el.flash, el.skip);
  return el;
}

async function opening(el) {
  const run = [], go = (node, frames, o) => { const a = node.animate(frames, { fill: 'both', easing: 'cubic-bezier(.22, 1, .36, 1)', ...o }); run.push(a); return a; };
  const imgs = [el.full, el.fish, el.one, el.two].map(i => i.decode().catch(() => {}));
  await Promise.race([Promise.all(imgs), wait(3000)]);
  el.root.classList.add('go');
  const fx = lines(el.canvas), timers = [], then = (ms, f) => timers.push(setTimeout(f, ms));
  let skip;
  const skipped = new Promise(r => { skip = r; });
  const key = e => { if (e.key === 'Escape' || e.key === 'Enter' || e.key === ' ') { e.preventDefault(); skip(); } };
  el.skip.onclick = skip;
  addEventListener('keydown', key, true);

  // 0.0 the bars close in, the big letters rush past, the lime strokes draw themselves
  for (const [i, s] of [...el.kana.children].entries())
    go(s, [{ transform: `translateX(${i ? -60 : 60}%)`, opacity: 0 }, { transform: `translateX(${i ? -8 : 8}%)`, opacity: .16, offset: .3 },
      { transform: `translateX(${i ? 8 : -8}%)`, opacity: .16, offset: .75 }, { transform: `translateX(${i ? 60 : -60}%)`, opacity: 0 }], { duration: 2500, delay: 100, easing: 'linear' });
  [...el.svg.querySelectorAll('path')].forEach((p, i) => go(p, [{ strokeDashoffset: 1 }, { strokeDashoffset: 0 }], { duration: 620, delay: 450 + i * 75 }));

  // 1.1 the fish leaps in from the lower right, over the mark and back onto it
  go(el.fish, [
    { transform: 'translate(120%, 175%) rotate(48deg) scale(.7)', opacity: 1, easing: 'cubic-bezier(.2, .7, .3, 1)' },
    { transform: 'translate(-14%, -46%) rotate(-4deg) scale(1.16)', opacity: 1, offset: .52, easing: 'cubic-bezier(.5, 0, .7, .4)' },
    { transform: 'translate(-3%, 9%) rotate(-13deg) scale(.96, 1.03)', opacity: 1, offset: .76, easing: 'ease-out' },
    { transform: 'translate(1%, -3%) rotate(2deg) scale(1.02)', opacity: 1, offset: .88, easing: 'ease-in-out' },
    { transform: 'none', opacity: 1 }], { duration: 1250, delay: 1050 });
  for (let t = 1150; t < 2050; t += 60) then(t, () => fx.spray(el.fish, 5));
  then(2010, () => { fx.spray(el.fish, 40); shake(9); });

  // 2.4 the two words are cut in like brush strokes
  const cut = (w, delay) => go(w, [{ clipPath: 'polygon(-30% 0, -30% 0, -60% 100%, -60% 100%)', transform: 'translateX(-12%) skewX(-14deg)', opacity: 1 },
    { clipPath: 'polygon(-30% 0, 150% 0, 120% 100%, -60% 100%)', transform: 'none', opacity: 1 }], { duration: 520, delay });
  cut(el.one, 2350);
  cut(el.two, 2620);
  function shake(n) { return go(el.stage, [0, 1, -1, .7, -.5, .2, 0].map(k => ({ transform: `translate(${k * n}px, ${-k * n * .7}px)` })), { duration: 340, easing: 'linear' }); }
  then(2480, () => shake(5));
  then(2760, () => shake(7));

  // 3.3 white hit: the pieces become the whole logo, the stars light up
  then(3150, () => fx.power(2.2));
  go(el.flash, [{ opacity: 0 }, { opacity: 1, offset: .16 }, { opacity: 0 }], { duration: 760, delay: 3240, easing: 'ease-out' });
  go(el.full, [{ opacity: 0 }, { opacity: 1 }], { duration: 1, delay: 3350 });
  for (const n of [el.fish, el.one, el.two, el.svg]) then(3420, () => { n.style.visibility = 'hidden'; });
  then(3370, () => shake(16));
  then(3500, () => fx.power(.35));
  el.stars.forEach((s, i) => go(s, [{ transform: 'scale(0) rotate(-120deg)', opacity: 0 }, { transform: 'scale(1.5) rotate(10deg)', opacity: 1, offset: .5 },
    { transform: 'scale(0) rotate(90deg)', opacity: 0 }], { duration: 760, delay: 3420 + i * 150 }));
  go(el.full, [{ transform: 'scale(1.09)' }, { transform: 'scale(1)' }], { duration: 1500, delay: 3350 });

  await Promise.race([wait(5100), skipped]);
  removeEventListener('keydown', key, true);
  timers.forEach(clearTimeout);
  fx.power(0);
  setTimeout(fx.stop, 700);
  for (const n of [el.fish, el.one, el.two, el.svg, el.kana, el.skip, ...el.stars]) n.style.visibility = 'hidden';
  el.full.style.opacity = 1;
  run.forEach(a => a.cancel());
}

// ------------------------------------------------------------------ the quick setup
const DO = [['fish_on', 'Auto fishing', 'Fishes and sells at Flarg'], ['eden_on', 'Eden detector', "Can't run together with fishing"],
  ['auto_items', 'Strange Controller and Biome Randomizer', 'Used as soon as they are ready'], ['merchant_on', 'Merchant detection', 'Tells you when one arrives'],
  ['collect_on', 'Merchant buying', 'Buys what you pick on the Merchants page'], ['quest_on', 'Quest Board', 'Takes and claims quests'],
  ['memory_on', 'Memory Match', 'Plays it when it is ready'], ['clip_on', 'Clip rare auras', 'Saves a clip of your best rolls'],
  ['anti_afk', 'Anti-AFK', 'So you are never kicked for being away'], ['auto_reconnect', 'Auto reconnect', 'Rejoins your private server']];

const line = (label, hint, ...kids) => h('div', { class: 'qs-f' }, h('span', { class: 'qs-l', text: label }), h('div', { class: 'qs-c' }, kids), hint ? h('span', { class: 'hp', text: hint }) : null);
const check = (key, label, hint) => h('label', { class: 'qs-t' }, h('span', {}, h('b', { text: label }), hint ? h('span', { text: hint }) : null), switchEl(key, label));

function secret(key, saved, placeholder) {            // empty means unchanged: a saved one is never shown here
  const el = h('input', { class: 'in', type: 'password', spellcheck: 'false', autocomplete: 'off', 'aria-label': placeholder,
    placeholder: saved ? 'Already saved. Paste a new one only to change it' : placeholder });
  el._save = async () => {
    if (!el.value.trim()) return;
    await api.set(key, el.value.trim());
    el.value = '';
    el.placeholder = 'Saved';
  };
  el.addEventListener('change', () => el._save().catch(e => toast(e.message, 'bad', 5000)));
  return el;
}

function steps(live, pc) {
  const hook = secret('webhook_url', !!live.main_hook, 'https://discord.com/api/webhooks/...');
  const more = h('span', { class: 'hp' });
  const said = l => { more.textContent = l.length ? `${l.length} more webhook${l.length > 1 ? 's' : ''} added` : ''; };
  said(live.webhooks || []);
  const test = button('Send a test', async () => {
    await hook._save();
    const n = await api.do('hook_test');
    for (let i = 0; i < 20; i++) {                     // the shell only asks for this on the Discord page
      await wait(500);
      const t = (await api.state('discord')).live.hook_test;
      if (t && t.n === n && t.state !== 'sending') { toast(t.text, t.state === 'ok' ? 'good' : 'bad', 5000); break; }
    }
  });
  const bot = secret('bot_token', !!live.bot_token_set, 'Bot token');
  const speeds = [['0.7', 'Weak PC'], ['1', 'Normal'], ['1.4', 'Fast PC']].map(([v, l]) => h('button', { class: 'ch', type: 'button', text: l, 'data-v': v }));
  const paint = () => speeds.forEach(b => b.setAttribute('aria-pressed', String(Number(b.dataset.v) === S.settings.pc_speed)));
  speeds.forEach(b => b.addEventListener('click', async () => {
    try { await api.set('pc_speed', Number(b.dataset.v)); paint(); } catch (e) { toast(e.message, 'bad', 5000); }
  }));
  paint();
  const fact = (good, yes, no) => h('p', { class: 'qs-fact' + (good ? '' : ' bad'), text: good ? yes : no });
  return [
    { title: 'Your private server', sub: 'Lacus Makro joins it again after a disconnect and puts it in your biome posts.', el: [
      line('Private server link', '', text('private_server', { placeholder: 'https://www.roblox.com/share?code=...', label: 'Private server link' })),
      h('div', { class: 'qs-grid' }, check('fish_vip', 'I own VIP', 'It walks faster then'), check('vip_plus', 'I own VIP+', 'Auto Fischl buys its cards'))] },
    { title: 'Discord', sub: 'Biomes, merchants and problems are posted here.', save: hook._save, el: [
      line('Webhook', 'In Discord: channel settings, Integrations, Webhooks, Copy Webhook URL', hook, test),
      line('More webhooks', '', quickAdd(said)), more,
      h('details', { class: 'qs-more' }, h('summary', { text: 'Remote bot (optional)' }),
        line('Bot token', 'From the Discord Developer Portal. Keep it secret', bot),
        line('Your Discord user id', 'Only this account can use the bot', text('bot_owner', { placeholder: 'Blank = the owner of the bot', label: 'Discord user id' })),
        h('div', { class: 'qs-grid' }, check('bot_on', 'Remote bot on')))] },
    { title: 'What should it do?', sub: 'You can change every one of these later on its own page.', el: [h('div', { class: 'qs-grid' }, DO.map(d => check(...d)))] },
    { title: 'Your PC', sub: 'On a weak PC it waits longer for the game to draw.', el: [
      line('Speed', '', h('div', { class: 'chips', role: 'group', 'aria-label': 'PC speed' }, speeds)),
      h('div', { class: 'qs-grid' }, check('ui_motion', 'Animations', 'They rest while the macro runs')),
      fact(pc.ocr && pc.english, 'Text reader found', pc.ocr ? 'English is missing: add it in Windows under Time and language, else the macro misreads the game'
        : 'Windows has no text reader: add English under Time and language, the macro cannot read the game without it'),
      fact(pc.roblox, 'Roblox is open', 'Roblox is not open yet. That is fine, open it before you press Start'),
      h('p', { class: 'hp', text: 'Your settings are kept in ' + pc.folder })] },
  ];
}

async function setup(el, first) {
  let live = {}, pc = {};
  try { [live, pc] = await Promise.all([api.state('discord').then(s => s.live), api.do('setup.check')]); } catch (e) { toast(e.message, 'bad', 5000); }
  const all = steps(live, pc);
  const dots = all.map((s, i) => h('button', { class: 'qs-dot', type: 'button', 'aria-label': `${i + 1}: ${s.title}`, onclick: () => to(i) }));
  const title = h('h2', { class: 'qs-h' }), sub = h('p', { class: 'hp qs-sub' }), body = h('div', { class: 'qs-body' });
  const back = h('button', { class: 'b2', type: 'button', text: 'Back', onclick: () => to(now - 1) });
  const next = h('button', { class: 'b1', type: 'button' });
  const leave = h('button', { class: 'b2 qs-leave', type: 'button', text: first ? 'Skip setup' : 'Close' });
  const box = h('section', { class: 'qs', 'aria-label': 'Quick setup' }, h('div', { class: 'qs-top' }, h('div', { class: 'qs-dots' }, dots), leave),
    title, sub, body, h('div', { class: 'qs-foot' }, back, next));
  let now = -1;
  const save = async () => { try { await all[now]?.save?.(); return true; } catch (e) { toast(e.message, 'bad', 5000); return false; } };
  async function to(i) {
    if (i === now || i < 0) return;
    if (now >= 0 && !await save()) return;
    const dir = i > now ? 1 : -1, s = all[i];
    now = i;
    dots.forEach((d, k) => { d.classList.toggle('on', k === i); d.classList.toggle('was', k < i); });
    title.textContent = s.title;
    sub.textContent = s.sub;
    body.replaceChildren(...s.el);
    body.scrollTop = 0;
    back.style.visibility = i ? 'visible' : 'hidden';
    next.textContent = i === all.length - 1 ? "Let's go" : 'Next';
    if (!quiet()) for (const [k, n] of [title, sub, ...body.children].entries())
      n.animate([{ opacity: 0, transform: `translateX(${dir * 46}px) skewX(${dir * -6}deg)` }, { opacity: 1, transform: 'none' }], { duration: 380, delay: k * 45, easing: 'cubic-bezier(.22, 1, .36, 1)', fill: 'backwards' });
  }
  return new Promise(done => {
    const end = async () => {
      if (!await save()) return;
      try { await api.set('setup_done', true); } catch (e) { toast(e.message, 'bad', 5000); }
      done();
    };
    next.addEventListener('click', () => now === all.length - 1 ? end() : to(now + 1));
    leave.addEventListener('click', end);
    el.root.append(box);
    el.root.classList.add('setup');
    to(0);
    next.focus({ focusVisible: false });
  });
}

async function play(first, movie, form) {
  await sheet();
  const el = build(), shell = document.querySelector('.shell');
  if (shell) shell.inert = true;
  document.body.append(el.root);
  if (movie && !quiet()) await opening(el);
  else {
    el.root.classList.add('go', 'still');
    el.full.style.opacity = 1;
    for (const n of [el.fish, el.one, el.two, el.svg, el.kana, el.skip]) n.style.visibility = 'hidden';
  }
  if (form) await setup(el, first);
  if (shell) shell.inert = false;
  slash();
  const a = quiet() ? null : el.root.animate([{ opacity: 1, transform: 'none' }, { opacity: 0, transform: 'scale(1.08)' }], { duration: 380, easing: 'ease-in', fill: 'both' });
  if (a) { if (first) { a.onfinish = () => el.root.remove(); await wait(150); } else { await a.finished; el.root.remove(); } }
  else el.root.remove();
}

export const first = () => play(true, true, true);
export const again = movie => play(false, movie, !movie);
