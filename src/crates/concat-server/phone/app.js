// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

// The remote control's page. It shows what the program on the Mac says and
// asks it to do things; it keeps nothing but the key it was let in with.
'use strict';

const $ = (id) => document.getElementById(id);
const esc = (text) => String(text ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);
const ic = (name) => `<svg class="ic"><use href="#i-${name}"/></svg>`;
const clock = (seconds) => { const s = Math.max(0, Math.floor(seconds || 0)); return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`; };
/// What a button does: a name of GO, and what it is done with.
const go = (name, data = {}) => `data-go="${name}" data-with="${esc(JSON.stringify(data))}"`;
const pic = (name) => (name ? `<img class="i" loading="lazy" alt="" src="/file/${esc(name)}">` : '<div class="ph"></div>');

const KEY = 'tarvelo';
const TABS = [['trends', 'Тренды', 'trend'], ['films', 'Ролики', 'chat'], ['queue', 'Очередь', 'queue'], ['videos', 'Видео', 'film'], ['reels', 'Instagram', 'insta'], ['link', 'Ссылка', 'link']];
/// `room` is a film or a chat that is looked into, `want` the one that is
/// still being opened on the Mac.
const at = { tab: 'films', room: false, want: null, kept: false, study: false, link: null };
const STEP = { story: 0, people: 1, board: 2, voice: 3, video: 4, montage: 5, publish: 6 };
let state = null;
let version = '';
let lastHeard = null;
let misses = 0;
let notice = null;
let watched = null;

// ── talking to the Mac ──

async function call(path, body, raw) {
  const wait = new AbortController();
  const timer = setTimeout(() => wait.abort(), raw ? 180000 : 15000);
  try {
    const options = body === undefined
      ? {}
      : { method: 'POST', headers: { 'X-Tarvelo': '1' }, body: raw ? body : JSON.stringify(body) };
    const answer = await fetch(path, { ...options, credentials: 'same-origin', cache: 'no-store', signal: wait.signal });
    const said = await answer.json();
    if (answer.ok) return said;
    const error = new Error(said.error || 'Не получилось.');
    error.status = answer.status;
    error.seconds = said.seconds;
    throw error;
  } finally {
    clearTimeout(timer);
  }
}

const recall = () => { try { return localStorage.getItem(KEY); } catch { return null; } };
function remember(key) {
  try { localStorage.setItem(KEY, key); } catch { /* the address still has it */ }
  // The icon put on the screen begins at this address.
  history.replaceState(null, '', `/#k=${key}`);
}
const phoneName = () => (/iPhone/.test(navigator.userAgent) ? 'iPhone'
  : /iPad|Macintosh/.test(navigator.userAgent) && navigator.maxTouchPoints > 1 ? 'iPad'
  : /Android/.test(navigator.userAgent) ? 'Android' : 'Браузер');

async function enter() {
  const hash = new URLSearchParams(location.hash.slice(1));
  const code = hash.get('p');
  if (code) {
    history.replaceState(null, '', '/');
    try {
      await pair(code);
      return;
    } catch (error) {
      if (!error.status) { showGone(); return; }
      if (!recall()) { showDoor(trouble(error)); return; }
    }
  }
  const key = hash.get('k') || recall();
  if (!key) { poll(true); return; }
  try {
    await call('/api/enter', { key });
    remember(key);
    poll();
  } catch (error) {
    if (error.status === 401) showDoor('Этот телефон отключён на Mac. Отсканируйте новый код.');
    else if (error.status) showDoor(trouble(error));
    else showGone();
  }
}

async function pair(code) {
  const { key } = await call('/api/pair', { code, name: phoneName() });
  remember(key);
  // Anew, so that the icon on the screen gets the key too.
  location.reload();
}

const trouble = (error) => (error.status === 401 ? 'Код не подошёл. Он действует 10 минут и только для одного телефона: нажмите на Mac «Новый код».'
  : error.status === 429 ? `Слишком много попыток. Подождите ${error.seconds} с.`
  : error.status ? error.message : 'Mac не отвечает.');

let timer = 0;
let polling = false;
async function poll(first) {
  clearTimeout(timer);
  if (polling) return;
  polling = true;
  let wait = 2000;
  try {
    const said = await call(`/api/state?v=${version}`);
    lastHeard = new Date();
    const back = misses > 0;
    misses = 0;
    $('gone').hidden = true;
    if (!said.same) { version = said.version; state = said.state; draw(); }
    else if (back) drawHead();
  } catch (error) {
    if (error.status === 401) {
      polling = false;
      state = null; version = '';
      // What is said there already says more.
      if ($('gone').dataset.door !== '1' || $('gone').hidden) showDoor(first || !recall() ? '' : 'Этот телефон отключён на Mac. Отсканируйте новый код.');
      return;
    }
    misses += 1;
    // One may be lost on the way.
    if (misses >= 2 || !state) { showGone(); wait = 10000; }
    if (state) drawHead();
  }
  polling = false;
  if (!document.hidden) timer = setTimeout(poll, wait);
}
document.addEventListener('visibilitychange', () => { if (!document.hidden && $('gone').dataset.door !== '1') poll(); });

/// Does `order` on the Mac. Where it costs something the Mac answers with
/// what it costs, and the person is asked.
async function act(order, quiet) {
  try {
    const said = await call('/api/do', order);
    if (said.agree) {
      const yes = order.do.startsWith('reel')
        ? await ask('Выложить в Instagram?', said.text, 'Выложить')
        : order.do === 'publish'
        ? await ask('Выложить в Instagram?', `${said.text}\n\nВернуть будет нельзя, только удалить в Instagram.`, 'Выложить')
        : await ask('Это платно', said.text, 'Согласен');
      return yes ? act({ ...order, agreed: said.agree }, quiet) : false;
    }
    version = '';
    poll();
    return true;
  } catch (error) {
    if (error.status === 401) { poll(); return false; }
    if (!quiet) toast(error.status ? error.message : 'Mac не ответил. Проверьте, сделано ли это.', true);
    return false;
  }
}

/// What `order` is answered with, or nothing when it is refused.
async function tell(order) {
  try { return await call('/api/do', order); } catch (error) {
    toast(error.status ? error.message : 'Mac не ответил.', true);
    return null;
  }
}

/// Everything anew, now.
async function fresh() {
  try {
    const said = await call('/api/state?v=');
    version = said.version;
    state = said.state;
    draw();
  } catch { /* the next look will say so */ }
}

// ── pages over the page ──

function showDoor(why) {
  const gone = $('gone');
  gone.dataset.door = '1';
  gone.innerHTML = `<form class="center" id="door"><img src="/icon.png" alt="">
    <div><div class="title">Подключить к Mac</div><div class="m">На Mac: Настройки, Пульт для телефона. Наведите камеру телефона на QR-код.</div></div>
    ${why ? `<div class="w">${esc(why)}</div>` : ''}
    <div class="m s">или введите ключ вручную</div>
    <input id="code" autocomplete="off" autocapitalize="none" autocorrect="off" spellcheck="false" placeholder="ключ с экрана Mac" aria-label="Ключ с экрана Mac">
    <button class="b r wide">Подключить</button>
    <div class="k s m">Чтобы на экране телефона появился значок, после подключения нажмите «Поделиться», затем «На экран Домой».</div></form>`;
  gone.hidden = false;
  $('door').addEventListener('submit', async (event) => {
    event.preventDefault();
    const code = $('code').value.trim();
    if (!code) return;
    try { await pair(code); } catch (error) { showDoor(trouble(error)); }
  });
}

function showGone() {
  const when = lastHeard ? `Последняя связь в ${lastHeard.toLocaleTimeString('ru', { hour: '2-digit', minute: '2-digit' })}. ` : '';
  const gone = $('gone');
  gone.dataset.door = '';
  gone.innerHTML = `<div class="center"><div class="mark">${ic('mac')}</div><div class="title">Mac недоступен</div>
    <div class="m">${when}Отсюда сейчас ничего сделать нельзя.</div>
    <div class="k">Проверьте:<br>• Mac включён, крышка открыта<br>• Tarvelo Studio запущена<br>• пульт включён в настройках<br>• дома телефон в том же Wi-Fi<br>• вне дома включён Tailscale</div>
    <button class="b r wide" ${go('again')}>Проверить снова</button>
    <div class="m s">Страница сама проверяет связь каждые 10 секунд</div></div>`;
  gone.hidden = false;
  clearTimeout(timer);
  timer = setTimeout(() => (version || state ? poll() : enter()), 10000);
}

let toastTimer = 0;
function toast(text, bad) {
  const box = $('toast');
  box.textContent = text;
  box.className = bad ? 'bad' : '';
  box.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { box.hidden = true; }, bad ? 7000 : 4000);
}

let closing = null;
function sheet(html, closed) {
  if (closing) { const last = closing; closing = null; last(); }
  $('sheet').innerHTML = `<div role="dialog" aria-modal="true">${html}</div>`;
  $('sheet').hidden = false;
  closing = closed || null;
}
function shut() {
  $('sheet').hidden = true;
  $('sheet').innerHTML = '';
  if (closing) { const last = closing; closing = null; last(); }
}
$('sheet').addEventListener('click', (event) => { if (event.target === $('sheet')) shut(); });

/// Asks, and says whether the answer was yes.
function ask(title, text, yes) {
  return new Promise((answer) => {
    sheet(`<b>${esc(title)}</b><div class="m pre">${esc(text)}</div><div class="row">
      <button class="b" ${go('close')}>Отмена</button><button class="b r" id="yes">${esc(yes)}</button></div>`, () => answer(false));
    $('yes').addEventListener('click', () => { closing = null; shut(); answer(true); });
  });
}

// ── drawing ──

/// Puts `html` into `box`, where it is another one than is there.
function put(box, html) {
  if (box.held === html) return false;
  box.held = html;
  box.innerHTML = html;
  return true;
}

function draw() {
  if (!state) return;
  const note = state.notice;
  // What the Mac said before the page was opened is old.
  if (notice !== null && note.token !== notice && note.text) toast(note.text, note.bad);
  notice = note.token;
  if (at.study && !state.breakdown && !state.trends.reading) at.study = false;
  arrive();
  drawHead();
  const main = $('main');
  // Another step begins where it is meant to be read from.
  const place = inRoom() ? `${state.project}/${state.chat.view}` : '';
  const moved = place !== at.place;
  at.place = place;
  const low = main.scrollHeight - main.scrollTop - main.clientHeight < 80;
  const html = { trends: drawTrends, films: drawFilms, queue: drawQueue, videos: drawVideos, reels: drawReels, link: drawLink }[at.tab]();
  const typing = document.activeElement?.id === 'link-field';
  const changed = put(main, html);
  if (changed && at.tab === 'link') fillLink(typing);
  // The cut and the publishing are at the top, a talk ends at the bottom.
  const talk = inRoom() && (state.chat.view < STEP.montage || state.afar.talk || state.chat.thinking);
  if (talk && changed && (low || moved || main.fresh)) main.scrollTop = main.scrollHeight;
  else if (place && moved) main.scrollTop = 0;
  main.fresh = false;
  const chat = inRoom();
  $('ask').hidden = !chat;
  drawSent(chat);
  put($('steps-foot'), chat && state.project ? drawStepFoot() : '');
  const toWatch = state.videos.filter((video) => !video.accepted).length;
  const unread = [...state.afar.projects, ...state.afar.talks].filter((held) => held.unread).length;
  const marks = { films: unread || '', queue: state.queue.need ? '!' : '', videos: toWatch || '', reels: state.reels.draft ? '!' : '' };
  put($('tabs'), TABS.map(([id, name, mark]) => `<button class="${at.tab === id ? 'on' : ''}" ${go('tab', { id })}>${ic(mark)}${name}${marks[id] ? `<i>${marks[id]}</i>` : ''}</button>`).join(''));
}

function drawHead() {
  const air = `<span class="on-air ${misses ? 'off' : ''}"><i></i>${misses ? 'нет связи' : 'Mac на связи'}</span>`;
  let html = '';
  if (at.tab === 'films' && (at.room || at.want)) {
    const chat = state.chat;
    const step = chat.steps[chat.view];
    const long = chat.view === STEP.montage && state.afar.montage ? `, ${clock(state.afar.montage.seconds)}` : '';
    const title = at.want ? at.want.title : state.project || 'Чат с Claude';
    html = `<div class="h"><button aria-label="Назад" ${go('leave-room')}>${ic('back')}</button><div><b class="small clamp" style="-webkit-line-clamp:1">${esc(title)}</b><div class="m s">${at.want ? 'открываю на Mac' : state.project ? `шаг «${esc(step.name)}»${long}` : 'любые вопросы, без ролика'}</div></div>${air}</div>`;
    if (state.project && !at.want) {
      html += `<div class="chips">${chat.steps.map((step, i) => `<button class="${i === chat.view ? 'on' : ''} ${step.accepted ? 'past' : ''}" ${go('do', { do: 'view', step: i })}>${step.accepted ? ic('ok') : ''}${esc(step.name)}</button>`).join('')}</div>`;
    }
  } else if (at.tab === 'trends' && at.study) {
    html = `<div class="h"><button aria-label="Назад" ${go('leave-study')}>${ic('back')}</button><b class="small">Разбор ролика</b>${air}</div>`;
  } else {
    html = `<div class="h"><b>${{ films: 'Мои ролики', trends: 'Тренды', queue: 'Очередь', videos: 'Готовые видео', reels: 'Мой Instagram', link: 'Ссылка' }[at.tab]}</b>${air}</div>`;
  }
  const held = $('head').querySelector('.chips');
  const left = held ? held.scrollLeft : null;
  if (put($('head'), html)) {
    const chips = $('head').querySelector('.chips');
    if (chips) {
      if (left !== null) chips.scrollLeft = left;
      const on = chips.querySelector('.on');
      if (on) chips.scrollLeft = on.offsetLeft - chips.clientWidth / 2 + on.clientWidth / 2;
    }
  }
}

const reading = (trends) => (trends.reading ? `<div class="k"><div class="row"><div class="grow">${esc(trends.reading)}</div><button class="b low fit" ${go('do', { do: 'stop-reading' })}>Остановить</button></div><div class="pb"><i></i></div></div>` : '');

function drawTrends() {
  if (at.study) return drawStudy();
  const trends = state.trends;
  let html = `<div class="row"><div class="m s grow">${esc(trends.title)}${trends.items.length ? `, роликов: ${trends.items.length}` : ''}${trends.found ? `<br>Найдено ${esc(trends.found)}` : ''}</div>
    <button class="b r low fit" ${trends.ready && !trends.reading ? '' : 'disabled'} ${go('search')}>${ic('search')}Новый поиск</button></div>`;
  if (!trends.ready) html += '<div class="k">Поиск трендов на Mac ещё не настроен. Ключ вводится только на Mac.</div>';
  html += reading(trends);
  if (state.breakdown && !trends.reading) {
    html += `<button class="b wide" ${go('open-study')}>Открыть последний разбор</button>`;
  }
  if (!trends.items.length && !trends.reading) html += '<div class="k m">Здесь появятся ролики, когда вы запустите поиск.</div>';
  html += trends.items.map((item, i) => `<div class="k trend"><div class="pic">${pic(item.picture)}<span>${i + 1}</span></div><div class="body">
    <div class="t clamp">${esc(item.title)}</div><div class="s l">${esc([item.owner && `@${item.owner.replace(/^@/, '')}`, item.since].filter(Boolean).join(', '))}</div>
    <div class="m s">${item.views ? `${esc(item.views)} просмотров<br>` : ''}${item.likes ? `${esc(item.likes)} лайков` : ''}${item.comments ? `, ${esc(item.comments)} комм.` : ''}</div>
    <div class="row"><button class="b r low" ${go('watch-trend', { i })}>Смотреть</button><button class="b low" ${trends.reading ? 'disabled' : ''} ${go('study', { link: item.link })}>Разбор</button></div></div></div>`).join('');
  return html;
}

function drawStudy() {
  const study = state.breakdown;
  if (!study) return reading(state.trends) || '<div class="k m">Разбора ещё нет.</div>';
  const first = study.first === null || study.first === undefined ? '' : `, первая фраза на ${String(study.first.toFixed(1)).replace('.', ',')} с`;
  return `<div class="row"><div style="width:70px">${study.picture ? `<img class="i" alt="" style="width:70px;height:94px" src="/file/${esc(study.picture)}">` : ''}</div><div class="grow"><div class="t clamp">${esc(study.title)}</div><div class="m s">${Math.round(study.seconds)} с, планов: ${study.shots.length}${first}</div></div></div>
    ${study.hold ? `<div class="k"><div class="t">На чём он держится</div><div class="pre">${esc(study.hold)}</div></div>` : ''}
    <div class="k"><div class="t">Кадры</div><div class="strip">${study.shots.map((shot) => pic(shot.picture)).join('')}</div>
      <div class="s">${study.shots.map((shot, i) => `<div><span class="l">${i + 1}. ${esc(shot.name)}</span> ${esc(shot.what)} <span class="m">${shot.seconds.toFixed(1).replace('.', ',')} с</span></div>`).join('')}</div></div>
    ${study.lines.length ? `<div class="k"><div class="t">Диалог</div><div class="s">${study.lines.map((line) => `${line.pause >= 0.5 ? `<div class="m">пауза ${line.pause.toFixed(1).replace('.', ',')} с</div>` : ''}<div><span class="l">${clock(line.at)} ${esc(line.who)}</span> ${esc(line.text)}</div>`).join('')}</div></div>` : ''}
    ${study.take ? `<div class="k"><div class="t">Что взять себе</div><div class="pre">${esc(study.take)}</div></div>` : ''}
    ${study.change ? `<div class="k"><div class="t">Что изменить</div><div class="pre">${esc(study.change)}</div></div>` : ''}
    <button class="b r wide" ${go('film')}>Сделать свой ролик</button><div class="m s" style="text-align:center">Создаст новый проект на Mac</div>`;
}

// ── the films ──

const inRoom = () => at.tab === 'films' && at.room && !at.want && Boolean(state.project || state.afar.talk);

/// Looks whether what was to be opened is open.
function arrive() {
  const want = at.want;
  if (want) {
    const there = want.talk ? state.afar.talk
      : want.name ? state.afar.projects.some((film) => film.open && film.name === want.name)
      : state.project && state.project !== want.before;
    if (there) { at.want = null; at.room = true; $('main').fresh = true; }
    else if (Date.now() - want.since > 20000) { at.want = null; at.room = false; toast('Mac не открыл это. Посмотрите, что на его экране.', true); }
  }
  if (at.room && !at.want && !state.project && !state.afar.talk) at.room = false;
}
function wantOpen(want) {
  at.tab = 'films';
  at.room = true;
  at.want = { ...want, since: Date.now() };
  $('main').scrollTop = 0;
  draw();
}

function drawFilms() {
  if (at.want) return '<div class="k"><div>Mac открывает. Это несколько секунд.</div><div class="pb"><i></i></div></div>';
  if (at.room) return drawChat();
  const { projects, talks } = state.afar;
  let html = `<button class="b r wide" ${go('new')}>${ic('plus')}Новый ролик</button>`;
  html += building();
  html += projects.map((film) => {
    const parts = film.clips ? `${film.step}. Готово ${film.ready} из ${film.clips} блоков` : film.last ? `${film.mine ? 'Вы: ' : ''}${film.last}` : film.step || '';
    return `<button class="k film" ${go('open', { name: film.name, title: film.title, open: film.open })}>${film.picture ? pic(film.picture) : `<div class="ph">${ic('film')}</div>`}<div class="grow"><div class="row"><span class="t grow one">${esc(film.title)}</span><span class="m s">${esc(film.time)}</span></div>
      <div class="s clamp ${film.writing ? 'l' : 'm'}" style="margin-top:3px">${film.writing ? 'Claude пишет…' : esc(parts)}</div>${film.unread ? '<div class="s l">новый ответ</div>' : film.open ? '<div class="s g">открыт на Mac</div>' : ''}</div></button>`;
  }).join('');
  if (!projects.length) html += '<div class="k m">Роликов ещё нет. Нажмите «Новый ролик» и расскажите идею.</div>';
  html += `<button class="k film" ${go('talk', { fresh: true })}>${ic('chat')}<div class="grow"><div class="t">Чат с Claude</div><div class="m s">новый вопрос, без ролика</div></div></button>`;
  html += talks.map((talk) => `<button class="k film" ${go('talk', { name: talk.name })}><div class="grow"><div class="row"><span class="grow one">${esc(talk.title)}</span><span class="m s">${esc(talk.time)}</span></div><div class="s one ${talk.writing || talk.unread ? 'l' : 'm'}">${talk.writing ? 'Claude пишет…' : esc(talk.last)}</div></div></button>`).join('');
  return html;
}

/// The film that is being put together, wherever one looks.
function building() {
  const made = state.afar.export;
  if (made.phase !== 1) return '';
  return `<div class="k"><div class="t">Собираю ${made.other ? 'другой ролик' : 'ролик'}, ${made.percent} %</div><div class="pb real"><i style="width:${made.percent}%"></i></div>
    <div class="m s">Телефон можно убрать. Mac доделает сам, результат появится во вкладке «Видео».</div><button class="b low wide" ${go('stop-build')}>Остановить</button></div>`;
}

function drawMontage() {
  const cut = state.afar.montage;
  if (!cut) return '';
  const made = state.afar.export;
  const busy = cut.hearing || made.phase === 1;
  let html = building();
  if (!cut.clips.length) return `${html}<div class="k">На монтаже пока пусто. Готовые блоки встают сюда сами, как только они сделаны.</div>`;
  const tap = (id, how, mark, word, off) => `<button class="tap" aria-label="${word}" ${off || busy ? 'disabled' : ''} ${go('clip', { id, how })}>${ic(mark)}</button>`;
  html += cut.clips.map((clip, i) => `<div class="k cut"><button class="shot" aria-label="Смотреть" ${go('watch-file', { file: clip.file, name: clip.name })}>${clip.picture ? pic(clip.picture) : `<video class="i" muted playsinline preload="metadata" src="/file/${esc(clip.file)}#t=0.5"></video>`}</button>
    <div class="grow"><div class="t clamp">${esc(clip.name)}</div><div class="m s">${Math.round(clip.seconds)} с</div></div>${tap(clip.id, 'up', 'up', 'Раньше', !i || !cut.row)}${tap(clip.id, 'down', 'dn', 'Позже', i === cut.clips.length - 1 || !cut.row)}${tap(clip.id, 'remove', 'x', 'Убрать', !cut.row)}</div>`).join('');
  if (!cut.row) html += '<div class="m s">Куски лежат друг на друге, поэтому порядок меняется на Mac или словами через Claude.</div>';
  html += `<div class="k"><div class="row"><span class="t grow">Субтитры</span><button class="switch ${cut.captions || cut.hearing ? 'on' : ''}" role="switch" aria-checked="${Boolean(cut.captions)}" aria-label="Субтитры" ${busy ? 'disabled' : ''} ${go('captions', { on: !cut.captions })}></button></div>
    ${cut.hearing ? `<div class="s l">Mac слушает речь${cut.left ? `, ещё кусков: ${cut.left}` : ''}</div><div class="pb"><i></i></div><button class="b low wide" ${go('do', { do: 'captions', how: 'stop' })}>Остановить</button>` : cut.trouble ? `<div class="s w">${esc(cut.trouble)}</div>` : ''}
    <button class="row" style="width:100%" ${busy ? 'disabled' : ''} ${go('styles')}><span class="m">Стиль</span><b style="margin-left:auto;font-size:15.5px">${esc(cut.style || 'выбрать')}</b>${ic('dn')}</button></div>
    <div class="row"><div class="m s grow">Точнее скажите Claude: «обрежь 2 секунды в начале второго блока».</div><button class="b low fit" ${busy ? 'disabled' : ''} ${go('undo')}>${ic('undo')}Отменить</button></div>
    ${made.phase === 3 ? `<div class="k s w">Сборка не вышла: ${esc(made.why)}</div>` : ''}
    <button class="b r wide" ${busy ? 'disabled' : ''} ${go('build')}>Собрать ролик</button>`;
  const film = state.afar.films[0];
  if (film) html += `<button class="b wide" ${go('watch-film', { file: film.file })}>Смотреть последний готовый</button>`;
  return html;
}

function drawPublish() {
  const { films, out } = state.afar;
  const film = films.find((held) => held.file === at.film) || films[0];
  let html = building();
  if (!film) return `${html}<div class="k"><div>Сначала соберите ролик. Это кнопка «Собрать ролик» на шаге «Монтаж».</div><button class="b r wide" ${go('do', { do: 'view', step: STEP.montage })}>К монтажу</button></div>`;
  html += `<div class="k row" style="align-items:flex-start"><button style="flex:none" aria-label="Смотреть" ${go('watch-film', { file: film.file })}><video class="i" style="width:96px;height:134px" muted playsinline preload="metadata" src="/file/${esc(film.file)}#t=0.5"></video></button>
    <div class="grow" style="margin:0"><div class="t">${esc(film.name)}</div><div class="m s">Аккаунт: ${esc(out.account || 'ещё не проверен')}</div>${film.published ? '<div class="s w">Этот ролик уже отправляли</div>' : ''}${out.link ? `<a class="s l" target="_blank" rel="noreferrer" href="${esc(/^https:/.test(out.link) ? out.link : '#')}">Открыть выложенный</a>` : ''}
    ${films.length > 1 ? `<button class="b low fit" style="margin-top:8px" ${go('pick-film')}>Другой ролик</button>` : ''}</div></div>
    <div class="k"><div class="row"><span class="t grow">Описание</span><button class="l s" ${state.chat.thinking ? 'disabled' : ''} ${go('do', { do: 'caption-write' })}>Написать с Claude</button></div>
    <button style="text-align:left;width:100%" class="pre s ${out.caption ? '' : 'm'}" ${go('caption')}>${esc(out.caption || 'Нажмите, чтобы написать')}</button></div>`;
  if (out.busy) return `${html}<div class="k"><div>${out.busy === 1 ? 'Узнаю ваш аккаунт…' : 'Отправляю в Instagram…'}</div><div class="pb"><i></i></div></div>`;
  return html + (out.account
    ? `<button class="b r wide" ${go('do', { do: 'publish', file: film.file })}>Выложить в Instagram</button><div class="m s" style="text-align:center">Перед отправкой спрошу ещё раз</div>`
    : `<button class="b r wide" ${go('do', { do: 'read-account' })}>Проверить аккаунт</button><div class="m s" style="text-align:center">Только посмотрит, куда выкладывать. Ничего не отправит.</div>`);
}

const CARD = ['ждёт вас', 'делается', 'готово', 'не вышло'];
function drawChat() {
  const chat = state.chat;
  let html = state.project ? { [STEP.montage]: drawMontage, [STEP.publish]: drawPublish }[chat.view]?.() || '' : '';
  if (chat.signedOut) html += '<div class="need"><div class="row w"><span class="t">Нужны вы на Mac</span></div><div>Claude просит войти в аккаунт. Это делается только на Mac: Настройки, Аккаунты.</div></div>';
  html += `<button class="pick" ${go('skills')}><span>Скиллы</span><b class="one">${esc(chat.skills?.length ? chat.skills.join(', ') : 'не выбраны')}</b>${ic('dn')}</button>`;
  if (chat.sheet) html += `<details class="k"><summary class="t">Что уже готово в этом шаге</summary><div class="pre s">${esc(chat.sheet)}</div></details>`;
  if (!chat.said.length) html += '<div class="k m">Разговора ещё не было. Напишите или скажите Claude, что нужно.</div>';
  html += chat.said.map(drawSaid).join('');
  html += chat.cards.map((card) => drawCard(card, chat)).join('');
  if (chat.thinking) html += `<div class="say"><div class="who">Claude</div>${chat.live ? `<div class="pre">${esc(chat.live)}</div>` : ''}<div class="m s">${esc(chat.doing || 'Думает…')}</div><div class="row" style="margin-top:8px"><button class="b low fit" ${go('do', { do: 'stop-asking' })}>Остановить</button></div></div>`;
  return html;
}

// A heading, a list and a word in bold, as Claude writes them.
function rich(text) {
  return esc(text).split('\n').filter((line) => !/^\s*([-*_]\s*){3,}$/.test(line)).map((line) => line
    .replace(/^\s*#+\s*(.*)$/, (_, name) => `<b>${name.replace(/\*\*/g, '')}</b>`)
    .replace(/\*\*(.+?)\*\*/g, '<b>$1</b>').replace(/^(\s*)[-*] /, '$1• ')).join('\n');
}

function drawSaid(said) {
  const time = said.time ? `<span class="m">${esc(said.time)}</span>` : '';
  const text = said.mine || said.trouble ? esc(said.text) : rich(said.text);
  const body = said.brief ? `<details><summary><b>${esc(said.brief)}</b>${said.note ? `<div class="m s">${esc(said.note)}</div>` : ''}<div class="s l">Показать</div></summary><div class="pre s">${text}</div></details>` : `<div class="pre">${text}</div>`;
  const name = said.trouble ? 'Не получилось' : said.mine ? 'Вы' : '<i class="ai"></i>Claude';
  return `<div class="from ${said.mine ? 'mine' : ''}">${name} ${time}</div><div class="say ${said.mine ? 'mine' : ''} ${said.trouble ? 'bad' : ''}">${body}${said.changes.map((change) => drawChange(said, change)).join('')}</div>`;
}

function drawChange(said, change) {
  const way = (how) => go('do', { do: 'change', how, at: said.at, index: change.index });
  const end = [
    `<div class="row"><button class="b low" ${way('leave')}>Оставить</button><button class="b r low" ${way('apply')}>Применить</button></div>`,
    `<div class="row s"><span class="g grow">Применено</span>${change.undoes ? `<button class="b low fit" ${way('undo')}>Вернуть</button>` : ''}</div>`,
    '<div class="s m">Оставлено как было</div>',
  ][change.state] || `<div class="s w">${esc(change.why)}</div>`;
  if (change.skill) {
    const ends = [
      `<button class="b r low wide" ${way('apply')}>Принять</button><div class="row" style="margin-top:8px"><button class="b low tight" ${way('leave')}>Отклонить</button><button class="b low tight" ${state.chat.thinking ? 'disabled' : ''} ${way('anew')}>Переделать</button></div>`,
      `<div class="row s"><span class="g grow">Скилл изменён</span><button class="b low fit" ${way('undo')}>Вернуть</button></div>`,
      '<div class="s m">Отклонено, скилл не изменён</div>',
    ][change.state] || `<div class="s w">${esc(change.why)}</div>`;
    return `<div class="change"><div class="s"><b>Изменение в скилле «${esc(change.skill)}»</b>${change.section ? `<br><span class="m">${esc(change.section)}</span>` : ''}</div>
      ${change.old ? `<div class="m s">Было</div><div class="was pre s">${esc(change.old)}</div>` : ''}<div class="m s">${change.old ? 'Станет' : 'Добавится'}</div><div class="will pre s">${esc(change.new)}</div><div style="margin-top:8px">${ends}</div></div>`;
  }
  return `<div class="change"><div class="s pre">${esc(change.text)}</div><div style="margin-top:8px">${end}</div></div>`;
}

function drawCard(card, chat) {
  const open = card.state === 0 || card.state === 3;
  const voice = chat.view === STEP.voice;
  const picture = chat.view === STEP.people || chat.view === STEP.publish;
  return `<div class="k"><div class="row"><span class="t grow">${esc(card.name)}</span><span class="s ${['m', 'l', 'g', 'w'][card.state]}">${card.seconds ? `${card.seconds} с, ` : ''}${card.taken ? 'принято' : CARD[card.state]}</span></div>
    ${card.why ? `<div class="s w">${esc(card.why)}</div>` : ''}
    <div class="s clamp" style="-webkit-line-clamp:4">${esc(card.text)}</div>
    ${voice ? `<button class="row s" style="width:100%" ${go('voices', { id: card.id })}><span class="m">Голос</span><b style="margin-left:auto">${esc(card.voice || 'выбрать')}</b>${ic('dn')}</button>` : ''}
    ${card.files.length && chat.view !== STEP.video && !voice ? `<div class="pics">${card.files.map((file, i) => `<button class="${i === card.chosen ? 'on' : ''}" aria-label="Картинка ${i + 1}" ${go('do', { do: 'picture', id: card.id, index: i })}><img alt="" loading="lazy" src="/file/${esc(file)}"></button>`).join('')}</div>` : ''}
    ${card.files.length && voice ? `<audio controls preload="none" style="width:100%" src="/file/${esc(card.files[card.chosen] || card.files[0])}"></audio>` : ''}
    ${open ? `<div class="s ${card.cost ? 'w' : 'm'}">${card.cost ? `Платно: ${esc(card.cost)}. Перед отправкой спрошу ещё раз.` : 'Бесплатно'}</div>
      <div class="row"><button class="b low" ${go('edit', { id: card.id })}>Изменить</button><button class="b r low" ${go('launch', { id: card.id })}>${voice ? 'Озвучить' : 'Сгенерировать'}</button></div>${picture ? own(card) : ''}`
    : card.state === 1 ? `<div class="pb"><i></i></div><button class="b low wide" ${go('do', { do: 'cancel', id: card.id })}>Отменить</button>`
    : !card.files.length ? '' : card.taken ? `<div class="row"><span class="g grow s">Принято</span><button class="b low fit" ${go('do', { do: 'unkeep', id: card.id })}>Вернуть на проверку</button></div>`
    : `${chat.view === STEP.video ? `<button class="b low wide" ${go('watch-video', { id: card.id })}>Смотреть</button>` : ''}<div class="row"><button class="b low" ${go('redo', { id: card.id })}>Переделать</button><button class="b r low" ${go('do', { do: 'keep', id: card.id, file: card.files[card.chosen] })}>Принять</button></div>${picture ? own(card, true) : ''}`}</div>`;
}

/// A picture of one's own, or one that is kept for every film.
const own = (card, there) => `<div class="row"><button class="b low" ${go('own', { id: card.id })}>${ic('cam')}Своё фото</button><button class="b low" ${go('library', { id: card.id })}>Из библиотеки</button></div>${there ? `<div class="row"><button class="b low tight" ${go('anew', { id: card.id })}>Ещё вариант</button><button class="b low tight" ${go('do', { do: 'shelve', id: card.id })}>В библиотеку</button></div>` : ''}`;

function drawStepFoot() {
  const chat = state.chat;
  let html = '';
  if (chat.hasCards) {
    html += `<div class="row" style="margin-bottom:8px"><button class="b low" ${chat.thinking ? 'disabled' : ''} ${go('prepare')}>${chat.cards.length ? 'Подготовить заново' : 'Подготовить карточки'}</button>${chat.open > 1 ? `<button class="b low" ${go('launch')}>Запустить все ${chat.open}</button>` : ''}<button class="b low fit" aria-label="Чем делать" ${go('with')}>Чем делать</button></div>`;
  }
  if (chat.over) return html;
  const accept = chat.view === chat.current;
  const last = chat.view >= chat.steps.length - 1;
  html += `<div class="row">${accept ? `<button class="b r" ${chat.thinking ? 'disabled' : ''} ${go('do', { do: 'accept', step: chat.view })}>${ic('ok')}Принять шаг</button>` : ''}${last ? '' : `<button class="b" ${go('do', { do: 'view', step: chat.view + 1 })}>Дальше</button>`}</div>`;
  if (accept && !last) html += '<div class="m s" style="text-align:center;margin-top:5px">«Дальше» пропускает шаг без принятия</div>';
  return html;
}

const JOB = [['Ждёт своей очереди', 'm'], ['Генерируется', 'l'], ['Готово', 'g'], ['Ошибка', 'w']];
const ago = (sent) => { const minutes = Math.floor((Date.now() / 1000 - sent) / 60); return !sent || minutes < 0 ? '' : minutes < 1 ? ', только что' : minutes < 120 ? `, уже ${minutes} мин` : `, уже ${Math.floor(minutes / 60)} ч`; };
function drawQueue() {
  const queue = state.queue;
  const count = (kind) => queue.jobs.filter((job) => job.state === kind).length;
  const [waiting, sent, done, failed] = [0, 1, 2, 3].map(count);
  let html = `<div class="m s">${queue.jobs.length ? `Идёт ${sent}, ждёт ${waiting}, готово ${done}, ошибок ${failed}. ${queue.running ? 'Mac не уснёт, пока идёт очередь.' : ''}` : 'Очередь пуста.'}</div>`;
  if (queue.need) {
    html += `<div class="need"><div class="row w">${ic('warn')}<span class="t">Нужны вы на Mac</span></div><div>${esc(queue.need)}</div><div class="s">Возможно, сайт просит войти или пройти проверку «я не робот». С телефона это сделать нельзя: пароль вводится только на Mac. Очередь стоит и ничего не потеряла.</div><button class="b r wide" ${go('do', { do: 'run' })}>Готово, продолжить</button></div>`;
  } else if (queue.running) {
    html += `<button class="b wide" ${go('do', { do: 'stop-queue' })}>Остановить очередь</button>`;
  } else if (waiting || sent) {
    html += `<button class="b r wide" ${go('do', { do: 'run' })}>Запустить очередь</button>`;
  }
  const order = [1, 0, 3, 2];
  html += [...queue.jobs].sort((a, b) => order.indexOf(a.state) - order.indexOf(b.state)).map((job) => {
    const [word, tone] = JOB[job.state];
    const again = job.state === 3 ? `<button class="b r low" ${go('do', { do: 'again', id: job.id })}>Ещё раз</button>` : '';
    return `<div class="k job">${pic(job.picture)}<div class="grow"><div class="t">${esc(job.name)}</div><div class="m s">${esc(job.model)}${job.seconds ? `, ${job.seconds} с` : ''}</div>
      <div class="s ${tone}" style="font-weight:600;margin-top:3px">${word}${job.state === 1 ? ago(job.sent) : ''}${job.why ? `: ${esc(job.why)}` : ''}</div>
      ${job.state === 1 && queue.running ? '<div class="pb" style="margin-top:8px"><i></i></div>' : ''}
      ${job.state === 1 ? '' : `<div class="row" style="margin-top:9px;gap:7px">${again}<button class="b low" ${go('remove', { id: job.id, name: job.name })}>Убрать</button></div>`}</div></div>`;
  }).join('');
  return html;
}

function drawVideos() {
  if (!state.project) return `<div class="k"><div>Здесь видео открытого ролика. Сначала откройте его.</div><button class="b r wide" ${go('tab', { id: 'films' })}>Мои ролики</button></div>`;
  const films = state.afar.films;
  const fresh = state.videos.filter((video) => !video.accepted);
  const kept = state.videos.filter((video) => video.accepted);
  const shown = at.kept ? kept : fresh;
  return `${building()}${films.length ? `<div class="t">Готовый ролик</div><div class="grid">${films.map((film) => `<button ${go('watch-film', { file: film.file })}><video class="i" muted playsinline preload="metadata" src="/file/${esc(film.file)}#t=0.5"></video><div class="t clamp" style="margin-top:7px">${esc(film.name)}</div><div class="s ${film.published ? 'g' : 'l'}">${film.published ? 'отправлен' : 'можно выложить'}</div></button>`).join('')}</div><div class="t">Блоки</div>` : ''}
    <div class="seg"><button class="${at.kept ? '' : 'on'}" ${go('kept', { on: false })}>Проверить ${fresh.length}</button><button class="${at.kept ? 'on' : ''}" ${go('kept', { on: true })}>Принятые ${kept.length}</button></div>
    ${shown.length ? `<div class="grid">${shown.map((video) => `<button ${go('watch-video', { id: video.id })}><video class="i" muted playsinline preload="metadata" src="/file/${esc(video.file)}#t=0.5"></video><div class="t" style="margin-top:7px">${esc(video.name)}</div><div class="s ${video.accepted ? 'g' : 'l'}">${video.seconds ? `${video.seconds} с, ` : ''}${video.accepted ? 'принято' : 'новое'}</div></button>`).join('')}</div>` : `<div class="k m">${at.kept ? 'Принятых видео ещё нет.' : 'Новых видео нет.'}</div>`}
    <div class="m s">Ролик «${esc(state.project)}»</div>`;
}

// ── the person's own clips ──

const copyRow = (trial, draft) => `<div class="k trend"><div class="pic">${pic(trial.picture)}</div><div class="body">
    <div class="t clamp">${draft ? '' : `${esc(trial.film)} · `}Копия ${trial.place}</div>
    <div class="s ${['l', 'l', 'g', 'w', 'w'][trial.state]}">${esc(trial.said)}</div>${trial.note ? `<div class="m s">${esc(trial.note)}</div>` : ''}
    <div class="s clamp" style="-webkit-line-clamp:3">${trial.writing ? '<span class="m">Claude пишет другое описание…</span>' : esc(trial.caption) || '<span class="w">Без описания</span>'}</div>
    <div class="row tight">${trial.file ? `<button class="b low" ${go('watch-file', { file: trial.file, name: `Копия ${trial.place}` })}>Смотреть</button>` : ''}${trial.link ? `<a class="b low" target="_blank" rel="noreferrer" href="${esc(trial.link)}">Открыть</a>` : ''}${trial.state > 2 ? `<button class="b r low" ${go('do', { do: 'reel-again', id: trial.id })}>Ещё раз</button>` : ''}${trial.state === 1 || trial.state === 2 ? '' : `<button class="b low" ${go('reel-more', { id: trial.id, draft })}>Ещё</button>`}</div></div></div>`;

function drawReels() {
  const reels = state.reels;
  const { preparing, draft, queue } = reels;
  let html = '';
  if (preparing) {
    const share = preparing.share;
    html += `<div class="k"><div class="t clamp">${esc(preparing.name)}</div><div class="row"><div class="grow">${esc(preparing.stopping ? 'Останавливаю' : preparing.what)}</div></div>
      <div class="pb ${share ? 'real' : ''}"><i${share ? ` style="width:${share}%"` : ''}></i></div>
      <div class="m s">${preparing.straight ? 'Копии выйдут сами, как только будут готовы.' : 'Когда копии будут готовы, вы посмотрите их здесь и нажмёте «Выложить».'}</div>
      <button class="b low wide" ${preparing.stopping ? 'disabled' : ''} ${go('do', { do: 'reel-stop' })}>Остановить</button></div>`;
  }
  if (draft) {
    html += `<div class="t">Копии готовы: ${esc(draft.film)}</div>${draft.rows.map((trial) => copyRow(trial, true)).join('')}
      <button class="row" style="text-align:left" ${go('reel-when')}><span class="grow">${esc(draft.when)}</span><span class="l">Изменить</span></button>
      <button class="b r wide" ${go('do', { do: 'reel-agree' })}>Выложить</button><button class="b low wide" ${go('reel-drop')}>Не нужны, удалить копии</button>`;
  }
  const waits = queue.some((trial) => trial.state === 0) || reels.wishes.length > 0;
  if (reels.wishes.length) {
    html += `<div class="t">В плане, ещё не сделаны</div>${reels.wishes.map((item) => `<div class="k trend"><div class="pic">${pic(item.picture)}</div><div class="body"><div class="t clamp">${esc(item.title)}</div><div class="s l">${esc(item.what)}</div>
      <div class="row"><button class="b low" ${go('do', { do: 'reel-unwish', at: item.at, id: item.id })}>Убрать из плана</button></div></div></div>`).join('')}`;
  }
  if (queue.length || waits) {
    const out = queue.filter((trial) => trial.state === 2).length;
    html += `<div class="row"><div class="t grow">${queue.length ? `Вышло ${out} из ${queue.length}` : 'План'}<div class="m s">За сутки: ${reels.lately} из ${reels.most}</div></div>${waits ? `<button class="b low fit ${reels.stopped ? 'r' : ''}" ${go('do', { do: 'reel-halt' })}>${reels.stopped ? 'Продолжить' : 'Остановить остальные'}</button>` : ''}</div>${queue.map((trial) => copyRow(trial, false)).join('')}`;
  }
  html += `<div class="row"><div class="m s grow">${esc(reels.account || (reels.none ? 'Instagram не подключён' : 'Аккаунт ещё не прочитан'))}${reels.items.length ? `<br>Ваших роликов: ${reels.items.length}` : ''}</div>
    <button class="b low fit" ${reels.reading ? 'disabled' : ''} ${go('do', { do: 'reels-read' })}>${reels.reading ? 'Читаю…' : 'Обновить'}</button></div>`;
  if (reels.none) html += '<div class="k">Подключить Instagram можно только на Mac: «Мой Instagram», «Подключить».</div>';
  else if (!reels.items.length && !reels.reading) html += '<div class="k m">Нажмите «Обновить», и здесь появятся ваши ролики.</div>';
  const closed = Boolean(preparing || draft);
  html += reels.items.map((item) => `<div class="k trend"><div class="pic">${pic(item.picture)}</div><div class="body"><div class="t clamp">${esc(item.title)}</div>
    <div class="s l">${esc(item.since)}</div><div class="m s">${esc(item.views)} просмотров, ${esc(item.likes)} лайков</div>
    <div class="row tight"><button class="b r low" ${closed ? 'disabled' : ''} ${go('copies', { id: item.id })}>Сделать копии</button><button class="b low" ${go('copies', { id: item.id, plan: true })}>В план</button></div></div></div>`).join('');
  return html;
}

/// How many versions, how often, and whether they are looked at before.
const wish = { id: '', count: 0, gap: 0, straight: false, start: 0 };

/// A moment as the phone's own date field wants it, and back.
const asField = (at) => { const day = new Date(at * 1000); return new Date(day - day.getTimezoneOffset() * 60000).toISOString().slice(0, 16); };
const asTime = (text) => Math.floor(new Date(text).getTime() / 1000) || 0;
const nextHour = () => (Math.floor(Date.now() / 3600000) + 1) * 3600;
const startField = (at) => `<input id="start" type="datetime-local" aria-label="Когда начать" min="${asField(Date.now() / 1000)}" value="${asField(at)}">`;
function copiesSheet() {
  const reels = state.reels;
  const item = reels.items.find((held) => held.id === wish.id);
  if (!item) { shut(); return; }
  const seg = (title, names, what, style = '') => `<div><div class="m s" style="margin-bottom:6px">${title}</div><div class="${style || 'seg'}">${names.map((name, value) => `<button class="${value === wish[what] ? 'on' : ''}" ${go('copies-set', { what, value })}>${esc(name)}</button>`).join('')}</div></div>`;
  sheet(`${titled('Пробные рилсы')}<div class="m clamp">${esc(item.title)}</div>
    ${seg('Сколько копий', reels.counts, 'count')}${seg('Пауза между ними', reels.gaps, 'gap', 'choices')}
    <div><div class="m s" style="margin-bottom:6px">Когда начать</div><div class="seg"><button class="${wish.start ? '' : 'on'}" ${go('copies-set', { what: 'start', value: 0 })}>Сразу</button><button class="${wish.start ? 'on' : ''}" ${go('copies-set', { what: 'start', value: 1 })}>В своё время</button></div>${wish.start ? startField(wish.start) : ''}</div>
    <button class="row" style="text-align:left" role="switch" aria-checked="${!wish.straight}" ${go('copies-set', { what: 'straight', value: !wish.straight })}><span class="grow">Сначала показать мне<span class="m s" style="display:block">${wish.straight ? 'Копии выйдут сами, без просмотра.' : 'Посмотрите копии и описания, потом нажмёте «Выложить».'}</span></span><span class="switch ${wish.straight ? '' : 'on'}"></span></button>
    <button class="b r wide" ${go('copies-go')}>${wish.straight ? (wish.start ? 'Запланировать' : 'Сделать и выложить') : 'Сделать копии'}</button>
    <div class="m s">За сутки выходит не больше ${reels.most}, лишние сами перейдут на следующий день. Сначала их видят только те, кто на вас не подписан. Mac должен быть включён, программа открыта.</div>`);
}

// ── a link ──

const megabytes = (bytes) => (bytes >= 1e9 ? `${(bytes / 1e9).toFixed(1).replace('.', ',')} ГБ` : `${bytes >= 1e7 ? Math.round(bytes / 1e6) : (Math.max(bytes, 1e5) / 1e6).toFixed(1).replace('.', ',')} МБ`);

function drawLink() {
  const link = state.link;
  const clip = link.clip;
  let html = `<form class="k" id="link-form"><input id="link-field" inputmode="url" autocomplete="off" autocapitalize="none" autocorrect="off" spellcheck="false" enterkeyhint="go" placeholder="Вставьте ссылку" aria-label="Ссылка на ролик"><button class="b r wide" ${link.doing ? 'disabled' : ''}>ОК</button></form>`;
  if (clip) {
    html += `<div class="k trend"><div class="pic">${pic(clip.picture)}</div><div class="body"><div class="t clamp">${esc(clip.title || 'Ролик без названия')}</div>
      ${clip.owner ? `<div class="m s">${esc(clip.owner)}</div>` : ''}<div class="m s">${esc([clip.site, clip.seconds && clock(clip.seconds)].filter(Boolean).join(' · '))}</div></div></div>`;
  }
  if (link.trouble) html += `<div class="k w">${esc(link.trouble)}</div>`;
  if (link.doing) {
    const share = link.doing.share;
    html += `<div class="k"><div class="row"><div class="t grow">${esc(link.doing.what)}</div>${share ? `<div class="l">${share} %</div>` : ''}</div>
      <div class="pb ${share ? 'real' : ''}"><i${share ? ` style="width:${share}%"` : ''}></i></div>
      <button class="b low wide" ${link.doing.stopping ? 'disabled' : ''} ${go('do', { do: 'link-stop' })}>Остановить</button></div>`;
  } else if (clip) {
    const wanted = [
      link.video ? '' : `<button class="b r" ${go('do', { do: 'link-video' })}>Скачать</button>`,
      link.text === null ? `<button class="b" ${go('do', { do: 'link-text' })}>Транскрибация</button>` : '',
    ].join('');
    if (wanted) html += `<div class="row">${wanted}</div>`;
  }
  if (link.video) {
    const video = link.video;
    html += `<div class="k"><div class="t g">Видео готово</div><div class="m s">MP4 · ${video.width} × ${video.height} · ${megabytes(video.bytes)}</div><a class="b r wide" download href="/file/${esc(video.file)}?save">${ic('save')}В телефон</a></div>`;
  }
  if (link.text) html += `<div class="k"><div class="t">Текст ролика</div><div class="pre">${esc(link.text)}</div><button class="b wide" ${go('copy-text')}>Скопировать</button></div>`;
  if (link.text === '') html += '<div class="k m">В этом ролике не слышно речи.</div>';
  if (!clip && !link.doing && !link.trouble) html += '<div class="k m s">Подойдёт ролик из Instagram, Facebook или YouTube. Если закрыть страницу, Mac продолжит, а результат останется здесь.</div>';
  return html;
}

/// What was typed stays when the rest is drawn anew.
function fillLink(typing) {
  const field = $('link-field');
  field.value = at.link ?? state.link.link;
  if (typing) field.focus();
}
$('main').addEventListener('input', (event) => { if (event.target.id === 'link-field') at.link = event.target.value; });
$('main').addEventListener('submit', async (event) => {
  event.preventDefault();
  const link = $('link-field').value.trim();
  if (!link) { toast('Сначала вставьте ссылку.', true); return; }
  $('link-field').blur();
  if (await act({ do: 'link-look', link })) at.link = null;
});

/// Over plain http, as at home, a browser has no clipboard to write to but
/// for what is selected.
async function copied(text) {
  try {
    if (navigator.clipboard && window.isSecureContext) { await navigator.clipboard.writeText(text); return true; }
  } catch { /* the other way may do */ }
  const held = document.createElement('textarea');
  held.value = text;
  held.readOnly = true;
  held.style.cssText = 'position:fixed;top:0;left:0;opacity:0;font-size:16px';
  document.body.append(held);
  held.select();
  held.setSelectionRange(0, text.length);
  let done = false;
  try { done = document.execCommand('copy'); } catch { /* said below */ }
  held.remove();
  return done;
}

// ── the player ──

function play({ source, pill, low, page }) {
  const over = $('over');
  over.innerHTML = `<video playsinline preload="auto" src="${esc(source)}"></video>
    <div class="top"><button class="round" aria-label="Назад" ${go('stop-watching')}>${ic('back')}</button><span class="pill">${esc(pill)}</span></div>
    <div class="mid" id="mid"><button class="big" id="big" aria-label="Играть">${ic('play')}</button></div>
    <div class="low-part"><div class="time"><span id="now">0:00</span><input id="seek" type="range" min="0" max="1000" value="0" aria-label="Место в ролике"><span id="all">0:00</span></div>${low}</div>`;
  over.hidden = false;
  const video = over.querySelector('video');
  const toggle = () => (video.paused ? video.play().catch(() => {}) : video.pause());
  $('mid').addEventListener('click', toggle);
  const show = () => { if (video.isConnected) $('big').style.visibility = video.paused ? 'visible' : 'hidden'; };
  let held = false;
  video.addEventListener('play', show);
  video.addEventListener('pause', show);
  video.addEventListener('loadedmetadata', () => { if (!video.isConnected) return; $('all').textContent = clock(video.duration); });
  video.addEventListener('timeupdate', () => {
    if (!video.isConnected) return;
    $('now').textContent = clock(video.currentTime);
    if (!held && video.duration) $('seek').value = (video.currentTime / video.duration) * 1000;
  });
  $('seek').addEventListener('input', () => { held = true; if (video.duration) video.currentTime = ($('seek').value / 1000) * video.duration; });
  $('seek').addEventListener('change', () => { held = false; });
  video.addEventListener('error', () => {
    if (!video.isConnected) return;
    $('mid').innerHTML = `<div class="k" style="max-width:300px;z-index:1">Ролик не открывается. ${page ? `Его адрес действует недолго.<a class="b r" style="text-decoration:none" target="_blank" rel="noreferrer" href="${esc(page)}">Открыть в Instagram</a>` : 'Возможно, файла уже нет на Mac.'}</div>`;
  });
  toggle();
}
function stopWatching() {
  const video = $('over').querySelector('video');
  if (video) { video.pause(); video.removeAttribute('src'); video.load(); }
  $('over').hidden = true;
  $('over').innerHTML = '';
  watched = null;
}

function watchTrend(i) {
  const items = state.trends.items;
  const item = items[i];
  if (!item) return stopWatching();
  const page = /^https:\/\/(www\.)?instagram\.com\//.test(item.link) ? item.link : '';
  play({
    source: `/clip/${item.clip || ''}`, pill: `${i + 1} из ${items.length}`, page,
    low: `<div><div class="t clamp">${esc(item.title)}</div><div class="s m">${esc([item.views && `${item.views} просмотров`, item.likes && `${item.likes} лайков`].filter(Boolean).join(', '))}</div>${item.why ? `<div class="s clamp" style="margin-top:5px">${esc(item.why)}</div>` : ''}</div>
      <div class="row"><button class="b r" ${go('study', { link: item.link })}>Разбор</button>${i + 1 < items.length ? `<button class="b" ${go('watch-trend', { i: i + 1 })}>Следующий</button>` : ''}</div>`,
  });
}
function watchVideo(id) {
  const video = state.videos.find((held) => held.id === id);
  if (!video) return stopWatching();
  watched = video;
  play({
    source: `/file/${video.file}`, pill: `${video.name}${video.seconds ? `, ${video.seconds} с` : ''}`,
    low: video.accepted
      ? `<div class="row">${save(video.file)}<button class="b" ${go('unkeep', { id })}>Вернуть на проверку</button></div>`
      : `<div class="row"><button class="b" ${go('redo', { id })}>Переделать</button><button class="b r" ${go('keep', { id })}>${ic('ok')}Принять</button></div><div class="row">${save(video.file)}</div>`,
  });
}

/// To the phone itself, under its own name.
const save = (file) => `<a class="b" download href="/file/${esc(file)}?save">${ic('save')}В телефон</a>`;
function watchFilm(file) {
  const film = state.afar.films.find((held) => held.file === file);
  if (!film) return;
  play({
    source: `/file/${film.file}`, pill: 'готовый ролик',
    low: `<div class="t">${esc(film.name)}</div><div class="row">${save(film.file)}<button class="b" ${go('to-step', { step: STEP.montage })}>Переделать</button></div>
      <button class="b r wide" ${go('to-step', { step: STEP.publish, file: film.file })}>Дальше: публикация</button>`,
  });
}

// ── pictures from the phone ──

/// Lets the person choose pictures, and sends them to the Mac; each comes
/// back with the name it has there.
function photos(many) {
  return new Promise((answer) => {
    const input = $('file');
    input.multiple = many;
    input.value = '';
    input.onchange = async () => {
      const done = [];
      const chosen = [...input.files].slice(0, 9);
      if (chosen.length) toast('Отправляю фото на Mac…');
      for (const file of chosen) {
        try {
          const { thumb, body } = await smaller(file);
          done.push({ thumb, name: (await call('/api/photo', body, true)).name });
        } catch (error) { toast(error.status ? error.message : 'Фото не отправилось.', true); }
      }
      if (done.length === chosen.length) $('toast').hidden = true;
      answer(done);
    };
    input.click();
  });
}
/// The picture as the Mac wants it: upright, a JPEG, no larger than needed.
async function smaller(file) {
  const text = await new Promise((yes, no) => {
    const reader = new FileReader();
    reader.onload = () => yes(reader.result);
    reader.onerror = no;
    reader.readAsDataURL(file);
  });
  const image = new Image();
  await new Promise((yes, no) => { image.onload = yes; image.onerror = no; image.src = text; });
  const drawn = (side) => {
    const less = Math.min(1, side / Math.max(image.naturalWidth, image.naturalHeight));
    const canvas = document.createElement('canvas');
    canvas.width = Math.round(image.naturalWidth * less);
    canvas.height = Math.round(image.naturalHeight * less);
    const pen = canvas.getContext('2d');
    // What is see-through would be black.
    pen.fillStyle = '#fff';
    pen.fillRect(0, 0, canvas.width, canvas.height);
    pen.drawImage(image, 0, 0, canvas.width, canvas.height);
    return canvas;
  };
  const body = await new Promise((yes, no) => drawn(2400).toBlob((blob) => (blob ? yes(blob) : no(new Error('no picture'))), 'image/jpeg', 0.92));
  return { thumb: drawn(240).toDataURL('image/jpeg', 0.8), body };
}
const thumbs = (held, from) => held.map((one, i) => `<div class="one-pic"><img alt="" src="${one.thumb}"><button type="button" aria-label="Убрать фото" ${go('drop', { from, i })}>${ic('x')}</button></div>`).join('');

/// Pictures that go with the next words in the chat.
let sent = [];
function drawSent(chat) {
  $('with-it').hidden = !chat || !sent.length;
  put($('with-it'), sent.length ? `<div class="thumbs">${thumbs(sent, 'sent')}</div>` : '');
}

// ── a new film ──

const form = { idea: '', photos: [], ratio: 0, network: null, skills: null };
function drawForm() {
  const box = $('form');
  if ($('idea')) form.idea = $('idea').value;
  const { ratios } = state.afar;
  box.innerHTML = `<div class="top"><button aria-label="Закрыть" ${go('leave-form')}>${ic('x')}</button><b>Новый ролик</b></div><div class="mid">
    <div class="idea"><textarea id="idea" aria-label="О чём ролик" placeholder="О чём ролик? Напишите или скажите голосом.">${esc(form.idea)}</textarea><button class="round" aria-label="Сказать голосом" ${go('voice')} data-into="idea">${ic('mic')}</button></div>
    <div class="thumbs">${thumbs(form.photos, 'form')}<button class="add" aria-label="Добавить фото" ${go('form-photo')}>${ic('cam')}</button>${form.photos.length ? '' : '<span class="m s">фото из телефона</span>'}</div>
    <div><div class="m s" style="margin-bottom:6px">Формат</div><div class="seg">${ratios.slice(0, 3).map((ratio, i) => `<button class="${i === form.ratio ? 'on' : ''}" ${go('form-ratio', { i })}>${esc(ratio)}</button>`).join('')}</div></div>
    <button class="pick" ${go('form-network')}><span>Сеть для видео</span><b>${esc(form.network === null ? 'выбрать позже' : state.chat.networks[form.network])}</b>${ic('dn')}</button>
    <button class="pick" ${go('form-skills')}><span>Скиллы</span><b>${esc(form.skills?.length ? form.skills.join(', ') : 'не выбраны')}</b>${ic('dn')}</button>
    </div><div class="end"><button class="b r wide" ${go('create')}>Создать</button><div class="m s" style="margin-top:8px">Claude начнёт с сюжета. Генерации пока нет.</div></div>`;
  box.hidden = false;
}

// ── sheets ──

const titled = (title) => `<div class="row"><b class="grow">${title}</b><button aria-label="Закрыть" ${go('close')}>${ic('x')}</button></div>`;
const option = (name, on, act, note) => `<button class="opt ${on ? 'on' : ''}" ${act}><span><span>${esc(name)}</span>${note ? `<div class="m s">${esc(note)}</div>` : ''}</span>${ic('ok')}</button>`;
const PAY = ['Бесплатно', 'Платно', 'Где как'];

/// What the step is made with.
function withSheet() {
  const chat = state.chat;
  const afar = state.afar;
  const films = chat.view === STEP.video;
  const row = (title, value, list) => `<button class="pick" ${go('with-list', { list })}><span>${title}</span><b>${esc(value || 'выбрать')}</b>${ic('dn')}</button>`;
  const seg = (title, names, on, what) => `<div><div class="m s" style="margin-bottom:6px">${title}</div><div class="seg">${names.map((name, value) => `<button class="${value === on ? 'on' : ''}" ${go('set', { what, value })}>${esc(name)}</button>`).join('')}</div></div>`;
  const mode = films ? afar.mode : afar.photoMode;
  const limit = films ? afar.limit : afar.photoLimit;
  let html = titled(films ? 'Чем делать видео' : 'Чем делать картинки');
  html += films ? row('Сеть', chat.networks[chat.network], 'network') : chat.flow ? '<div class="k">Картинки сейчас делаются во Flow. Это меняют на Mac.</div>' : row('Сеть', chat.photos[chat.photo], 'photo');
  if (films || !chat.flow) {
    html += row('Аккаунт', chat.accounts[chat.account], 'account');
    html += seg('Оплата', PAY, mode, films ? 'mode' : 'photo-mode');
    if (mode === 2) html += '<div class="m s">Бесплатно, где сайт это даёт, иначе платно, но не дороже предела.</div>';
    if (mode) html += `<label class="row"><span class="m">Не больше кредитов за ${films ? 'блок' : 'картинку'}</span><input class="num" id="limit" inputmode="numeric" value="${limit || ''}" placeholder="0" data-what="${films ? 'limit' : 'photo-limit'}"></label>`;
    html += films ? seg('Качество', afar.sizes.map((size) => size.toLowerCase()), afar.size, 'size') + seg('Формат', afar.ratios.slice(0, 3), afar.ratio, 'ratio') : seg('Сколько вариантов', [1, 2, 3, 4], afar.photoCount - 1, 'photo-count');
  }
  sheet(`${html}<button class="b r wide" ${go('with-done')}>Готово</button>`);
}
/// The limit that was typed is kept; false when the Mac did not take it.
async function keepLimit() {
  const box = $('limit');
  if (!box) return true;
  const value = Number(box.value.replace(/\D/g, '') || 0);
  const held = box.dataset.what === 'limit' ? state.afar.limit : state.afar.photoLimit;
  return value === held || Boolean(await tell({ do: 'set', what: box.dataset.what, value }));
}

/// What goes out, with what, and for how much, before it does.
async function launchSheet(id) {
  const plan = await tell(id === undefined ? { do: 'launch' } : { do: 'launch', id });
  if (!plan) return;
  const count = plan.rows.length;
  const line = (name, value, tone = '') => (value ? `<div class="kv ${tone}"><span>${name}</span><b>${esc(value)}</b></div>` : '');
  const have = (what) => {
    const with_ = plan.rows.filter((row) => row[what] > 0).length;
    return [with_ === count ? (count === 1 ? 'есть' : `у всех ${count}`) : with_ ? `у ${with_} из ${count}` : 'нет', with_ === count ? 'g' : 'w'];
  };
  const voice = state.chat.view === STEP.voice;
  const waits = plan.rows.filter((row) => row.waits).length;
  let html = line(count === 1 ? 'Что' : plan.films ? 'Блоков' : voice ? 'Реплик' : 'Картинок', count > 1 ? `${count}, по одному` : plan.rows[0].name);
  html += line(voice ? '' : 'Сеть', [plan.model, plan.size?.toLowerCase()].filter(Boolean).join(', '));
  if (!voice) html += line('Аккаунт', plan.account);
  if (plan.films) html += line('Озвучка приложена', ...have('sounds')) + line('Фото героев', ...have('pictures')) + line('Длина', plan.rows.map((row) => `${row.seconds} с`).join(', '));
  html += line('Цена', plan.free ? 'бесплатно' : plan.most ? `до ${plan.most} кредитов` : plan.agreed.split('\n').join(', '), plan.free ? '' : 'w');
  sheet(`<b>${voice ? 'Запустить озвучку?' : 'Запустить генерацию?'}</b><div class="k">${html}</div>
    ${waits ? `<div class="m s">${waits === 1 ? 'Одна карточка ждёт' : `Ждут другую карточку: ${waits}.`} Mac отправит их сам, когда та будет готова.</div>` : ''}
    ${plan.troubles.length ? `<div class="need"><div class="t w">Сначала нужно</div>${plan.troubles.map((why) => `<div>${esc(why)}</div>`).join('')}${voice ? '' : `<button class="b wide" ${go('with')}>Чем делать</button>`}</div>` : ''}
    <div class="row"><button class="b" ${go('close')}>Отмена</button><button class="b r" ${plan.troubles.length ? 'disabled' : ''} ${go('send', { id, agreed: plan.agreed })}>Запустить</button></div>`);
}

async function skillsSheet(chosen, pick) {
  const said = await tell({ do: 'skills' });
  if (!said) return;
  const held = chosen || said.skills.filter((skill) => skill.chosen).map((skill) => skill.name);
  sheet(`${titled('Скиллы')}<div class="m s">Можно несколько. Claude будет работать по ним.</div><div>${said.skills.map((skill) => option(skill.name, held.includes(skill.name), go(pick, { name: skill.name }), skill.note)).join('') || '<div class="m">На Mac скиллов ещё нет.</div>'}</div><button class="b r wide" ${go('close')}>Готово</button>`);
}

// ── the voice ──

/// Writes what is said into the box `into`. A browser lends the microphone
/// to a protected address only; elsewhere there is the one on the keyboard.
async function voice(into) {
  if (!navigator.mediaDevices?.getUserMedia || !window.MediaRecorder) {
    $(into).focus();
    toast('Нажмите значок микрофона на клавиатуре телефона и говорите.');
    return;
  }
  let stream;
  try { stream = await navigator.mediaDevices.getUserMedia({ audio: true }); } catch {
    $(into).focus();
    toast('Микрофон не разрешён. Можно говорить через микрофон на клавиатуре.', true);
    return;
  }
  const recorder = new MediaRecorder(stream);
  const parts = [];
  recorder.addEventListener('dataavailable', (event) => parts.push(event.data));
  const sound = new AudioContext();
  const meter = sound.createAnalyser();
  meter.fftSize = 64;
  sound.createMediaStreamSource(stream).connect(meter);
  const levels = new Uint8Array(meter.frequencyBinCount);
  const box = document.createElement('div');
  box.id = 'listening';
  box.innerHTML = `<div style="position:fixed;inset:0;z-index:5;background:#000a;display:flex;align-items:flex-end"><div style="width:100%;background:#1a1a1e;border-radius:26px 26px 0 0;padding:22px 18px calc(env(safe-area-inset-bottom) + 22px);display:flex;flex-direction:column;gap:16px;text-align:center"><b style="font-size:20px" id="ear-title">Слушаю</b><div class="wave">${'<i></i>'.repeat(15)}</div><div class="m" id="ear-time">0:00</div><div class="row"><button class="b" id="ear-no">Отмена</button><button class="b r" id="ear-yes">Готово</button></div><div class="m s">Mac запишет речь текстом. Вы увидите его до отправки.</div></div></div>`;
  document.body.append(box);
  const began = Date.now();
  const bars = [...box.querySelectorAll('.wave i')];
  const tick = setInterval(() => {
    meter.getByteFrequencyData(levels);
    bars.forEach((bar, i) => { bar.style.height = `${6 + (levels[i + 1] / 255) * 46}px`; });
    $('ear-time').textContent = clock((Date.now() - began) / 1000);
    if (Date.now() - began > 300000) end(true);
  }, 100);
  let over = false;
  const end = (keep) => {
    if (over) return;
    over = true;
    clearInterval(tick);
    recorder.addEventListener('stop', async () => {
      stream.getTracks().forEach((track) => track.stop());
      sound.close();
      if (keep) {
        $('ear-title').textContent = 'Mac записывает текст…';
        try {
          const { text } = await call('/api/hear', new Blob(parts, { type: recorder.mimeType }), true);
          const held = $(into);
          if (held && text) { held.value = [held.value.trim(), text].filter(Boolean).join(' '); grow(held); held.focus(); }
          if (!text) toast('Ничего не расслышал.', true);
        } catch (error) { toast(error.status ? error.message : 'Mac не ответил.', true); }
      }
      box.remove();
    });
    recorder.stop();
  };
  $('ear-no').addEventListener('click', () => end(false));
  $('ear-yes').addEventListener('click', () => end(true));
  recorder.start();
}

// ── buttons ──

function searchSheet(top, span) {
  const trends = state.trends;
  sheet(`<div class="row"><b class="grow">Новый поиск</b><button aria-label="Закрыть" ${go('close')}>${ic('x')}</button></div>
    <div><div class="m s" style="margin-bottom:6px">Искать роликов, до</div><div class="seg">${trends.tops.map((n, i) => `<button class="${i === top ? 'on' : ''}" ${go('wish', { top: i, span })}>${n}</button>`).join('')}</div></div>
    <div><div class="m s" style="margin-bottom:6px">За какой срок</div><div class="seg">${trends.spans.map((name, i) => `<button class="${i === span ? 'on' : ''}" ${go('wish', { top, span: i })}>${esc(name)}</button>`).join('')}</div></div>
    <button class="b r wide" ${go('price', { top, span })}>Дальше</button>`);
}

/// A film from the phone: what its buttons do.
const AFAR = {
  new: () => { form.skills ??= []; drawForm(); },
  'leave-form': () => { form.idea = $('idea').value; $('form').hidden = true; $('form').innerHTML = ''; },
  'form-ratio': ({ i }) => { form.ratio = i; drawForm(); },
  'form-photo': async () => { form.photos.push(...await photos(true)); form.photos.splice(9); if (!$('form').hidden) drawForm(); },
  'form-network': () => sheet(`${titled('Сеть для видео')}<div>${state.chat.networks.map((name, i) => option(name, form.network === i, go('form-net', { i }))).join('')}</div>`),
  'form-net': ({ i }) => { form.network = form.network === i ? null : i; shut(); drawForm(); },
  'form-skills': () => skillsSheet(form.skills, 'form-skill'),
  'form-skill': async ({ name }, button) => {
    form.skills = form.skills.includes(name) ? form.skills.filter((held) => held !== name) : [...form.skills, name];
    button.classList.toggle('on');
    drawForm();
  },
  drop: ({ from, i }) => { if (from === 'sent') { sent.splice(i, 1); draw(); } else { form.photos.splice(i, 1); drawForm(); } },
  create: async () => {
    const idea = $('idea').value.trim();
    if (!idea) { toast('Напишите или скажите, о чём ролик.', true); return; }
    const before = state.project;
    const order = { do: 'new', idea, photos: form.photos.map((one) => one.name), ratio: form.ratio, network: form.network, skills: form.skills };
    if (!(await act(order))) return;
    $('form').hidden = true;
    $('form').innerHTML = '';
    Object.assign(form, { idea: '', photos: [] });
    wantOpen({ title: 'Новый ролик', before });
  },
  open: async ({ name, title, open }) => {
    if (open) { at.room = true; $('main').fresh = true; draw(); return; }
    if (await act({ do: 'open', name })) wantOpen({ name, title });
  },
  talk: async ({ name }) => { if (await act(name ? { do: 'talk', name } : { do: 'talk' })) wantOpen({ talk: true, title: 'Чат с Claude' }); },
  'leave-room': () => { at.room = false; at.want = null; $('main').scrollTop = 0; draw(); },
  attach: async () => { sent.push(...await photos(true)); sent.splice(9); draw(); },
  skills: () => skillsSheet(null, 'skill'),
  skill: async ({ name }, button) => { if (await act({ do: 'skill', name })) button.classList.toggle('on'); },
  'with-list': async ({ list }) => {
    if (!(await keepLimit())) return;
    const chat = state.chat;
    const [names, on, title] = { network: [chat.networks, chat.network, 'Сеть для видео'], photo: [chat.photos, chat.photo, 'Сеть для картинок'], account: [chat.accounts, chat.account, 'Аккаунт'] }[list];
    sheet(`${titled(title)}<div>${names.map((name, index) => option(name, index === on, go('choose', { what: list, index }))).join('') || '<div class="m">Аккаунтов ещё нет. Войти можно только на Mac: Настройки, Аккаунты.</div>'}</div>`);
  },
  set: async ({ what, value }) => { if (await keepLimit() && await tell({ do: 'set', what, value })) { await fresh(); withSheet(); } },
  'with-done': async () => { if (await keepLimit()) { shut(); fresh(); } },
  launch: ({ id }) => launchSheet(id),
  send: async ({ id, agreed }) => {
    shut();
    if (await act(id === undefined ? { do: 'approve-all', agreed } : { do: 'approve', id, agreed })) toast(state.chat.view === STEP.video ? 'Отправлено в очередь. Идёт по одному.' : 'Запущено.');
  },
  own: async ({ id }) => { const [one] = await photos(false); if (one && await act({ do: 'own', id, photo: one.name })) toast('Ваше фото поставлено.'); },
  anew: async ({ id }) => {
    if (!(await ask('Ещё вариант?', 'Промпт останется тем же. Нынешняя картинка останется в папке ролика, а карточка снова будет ждать запуска.', 'Дальше'))) return;
    if (await act({ do: 'anew', id })) launchSheet(id);
  },
  library: async ({ id }) => {
    const said = await tell({ do: 'library' });
    if (said) sheet(`${titled('Библиотека')}<div>${said.items.map((kept) => `<button class="opt" ${go('take', { picture: kept.picture, id })}>${pic(kept.picture)}<span>${esc(kept.name)}<div class="m s">${esc(kept.kind)}</div></span></button>`).join('') || '<div class="m">Здесь ещё пусто. У готовой картинки нажмите «В библиотеку».</div>'}</div>`);
  },
  take: async ({ picture, id }) => { if (await act(id === undefined ? { do: 'take', picture } : { do: 'take', picture, id })) shut(); },
  voices: async ({ id }) => {
    const said = await tell({ do: 'voices' });
    if (!said) return;
    if (said.reading) { toast('Mac читает список голосов. Нажмите ещё раз через пару секунд.'); return; }
    const card = state.chat.cards.find((held) => held.id === id);
    sheet(`${titled('Голос')}<div>${said.voices.map((voice) => option(voice, card?.voice === voice, go('cast', { id, voice }))).join('')}</div>`);
  },
  cast: async ({ id, voice }) => { if (await act({ do: 'voice', id, voice })) shut(); },
  clip: async ({ id, how }) => {
    if (how === 'remove' && !(await ask('Убрать с монтажа?', 'Сам файл останется. Вернуть можно кнопкой «Отменить».', 'Убрать'))) return;
    act({ do: 'clip', id, how });
  },
  undo: async () => { if (await ask('Отменить последнюю правку?', 'Отменится последнее изменение на монтаже, где бы оно ни было сделано: здесь или на Mac.', 'Отменить правку')) act({ do: 'undo' }); },
  captions: ({ on }) => act({ do: 'captions', how: on ? 'on' : 'off' }),
  styles: async () => {
    const said = await tell({ do: 'styles' });
    if (said) sheet(`${titled('Стиль субтитров')}<div>${said.styles.map((style) => option(style.name, style.chosen, go('style', { style: style.id }))).join('')}</div>`);
  },
  style: async ({ style }) => { if (await act({ do: 'captions', how: 'style', style })) shut(); },
  build: async () => { if (await act({ do: 'build' })) $('main').scrollTop = 0; },
  'stop-build': async () => { if (await ask('Остановить сборку?', 'Ролик не будет дособран. Монтаж останется как есть.', 'Остановить')) act({ do: 'stop-build' }); },
  'watch-film': ({ file }) => watchFilm(file),
  'watch-file': ({ file, name }) => play({ source: `/file/${file}`, pill: name, low: '' }),
  'to-step': async ({ step, file }) => {
    if (file) at.film = file;
    if (!(await act({ do: 'view', step }))) return;
    stopWatching();
    at.tab = 'films';
    at.room = true;
    $('main').scrollTop = 0;
    draw();
  },
  'pick-film': () => sheet(`${titled('Какой ролик')}<div>${state.afar.films.map((film) => option(film.name, film.file === at.film, go('film-is', { file: film.file }))).join('')}</div>`),
  'film-is': ({ file }) => { at.film = file; shut(); draw(); },
  caption: () => sheet(`<b>Описание</b><textarea id="caption" style="min-height:34dvh" aria-label="Описание">${esc(state.afar.out.caption)}</textarea>
    <button class="row m s" ${go('voice')} data-into="caption">${ic('mic')}Можно сказать голосом</button>
    <div class="row"><button class="b" ${go('close')}>Отмена</button><button class="b r" ${go('save-caption')}>Сохранить</button></div>`),
  'save-caption': async () => { if (await act({ do: 'caption', text: $('caption').value })) shut(); },
};

const REELS = {
  copies: ({ id, plan }) => { Object.assign(wish, { id, count: Math.max(0, state.reels.counts.indexOf(state.reels.count)), gap: state.reels.gap ?? 4, straight: Boolean(plan), start: plan ? nextHour() : 0 }); copiesSheet(); },
  'copies-set': ({ what, value }) => {
    if ($('start')) wish.start = asTime($('start').value);
    wish[what] = what === 'start' && value ? wish.start || nextHour() : value;
    copiesSheet();
  },
  'copies-go': async () => {
    if ($('start')) wish.start = asTime($('start').value);
    const order = { do: 'reel-copies', ...wish };
    if ($('start') && !wish.start) { toast('Выберите день и время.'); return; }
    shut();
    if (await act(order)) { $('main').scrollTop = 0; toast(wish.start && wish.straight ? 'Запланировано. Mac сделает копии заранее.' : 'Mac делает копии. Страницу можно закрыть.'); }
  },
  'reel-more': ({ id, draft }) => sheet(`${titled('Копия')}<button class="b wide" ${go('reel-words', { id })}>Изменить описание</button>
    ${draft ? `<button class="b wide" ${go('reel-do', { do: 'reel-anew', id })}>Другое описание от Claude</button>` : ''}
    <button class="b wide w" ${go('reel-do', { do: 'reel-remove', id })}>Убрать эту копию</button>`),
  'reel-when': () => {
    const at = state.reels.draft?.start || nextHour();
    sheet(`${titled('Когда начать')}${startField(at)}<button class="b r wide" ${go('reel-start')}>Начать в это время</button><button class="b wide" ${go('reel-do', { do: 'reel-start', start: 0 })}>Сразу</button>`);
  },
  'reel-start': async () => {
    const start = asTime($('start').value);
    if (!start) { toast('Выберите день и время.'); return; }
    if (await act({ do: 'reel-start', start })) shut();
  },
  'reel-do': async (order) => { shut(); act(order); },
  'reel-words': ({ id }) => {
    const trial = [...(state.reels.draft?.rows || []), ...state.reels.queue].find((held) => held.id === id);
    if (!trial) { shut(); return; }
    sheet(`<b>Описание</b><textarea id="reel-text" style="min-height:34dvh" aria-label="Описание">${esc(trial.caption)}</textarea>
      <button class="row m s" ${go('voice')} data-into="reel-text">${ic('mic')}Можно сказать голосом</button>
      <div class="row"><button class="b" ${go('close')}>Отмена</button><button class="b r" ${go('reel-save', { id })}>Сохранить</button></div>`);
  },
  'reel-save': async ({ id }) => { if (await act({ do: 'reel-caption', id, text: $('reel-text').value })) shut(); },
  'reel-drop': async () => { if (await ask('Удалить копии?', 'Они ещё не выложены. Ролик в Instagram останется.', 'Удалить')) act({ do: 'reel-drop' }); },
};

const GO = {
  again: () => (state ? poll() : enter()),
  close: shut,
  tab: ({ id }) => { if (id === 'films' && at.tab === 'films' && !at.want) at.room = false; at.tab = id; $('main').fresh = true; $('main').scrollTop = 0; draw(); },
  do: (order) => act(order),
  search: () => searchSheet(state.trends.top, state.trends.span),
  wish: ({ top, span }) => searchSheet(top, span),
  price: async ({ top, span }) => {
    // The price is the Mac's word, for just this wish.
    if (!(await act({ do: 'wish', top, span }))) return;
    let trends;
    try { trends = (await call('/api/state?v=')).state.trends; } catch { toast('Mac не ответил.', true); return; }
    sheet(`<b>Поиск платный</b><div class="price"><div>до ${esc(trends.price)} $</div><div class="m s">до ${trends.tops[trends.top]} роликов, ${esc(trends.spans[trends.span]).toLowerCase()}</div></div>
      <div class="m">В этом месяце потрачено ${esc(trends.spent)} $ из ${esc(trends.limit)} $.</div>
      <div class="row"><button class="b" ${go('close')}>Отмена</button><button class="b r" ${go('find', { agreed: trends.price })}>Искать</button></div>`);
  },
  find: ({ agreed }) => { shut(); act({ do: 'find', agreed }); },
  study: async ({ link }) => {
    if (await act({ do: 'study', link })) { stopWatching(); at.tab = 'trends'; at.study = true; $('main').scrollTop = 0; if (state) { state.breakdown = null; state.trends.reading ||= 'Начинаю разбор…'; draw(); } }
  },
  'open-study': () => { at.study = true; $('main').scrollTop = 0; draw(); },
  'leave-study': () => { at.study = false; draw(); },
  film: async () => {
    if (!(await ask('Сделать свой ролик?', 'На Mac откроется новый проект, и Claude начнёт с сюжета. Открытый проект сохранится и закроется.', 'Создать'))) return;
    const before = state.project;
    if (await act({ do: 'film' })) { at.study = false; wantOpen({ title: 'Новый ролик', before }); }
  },
  'watch-trend': ({ i }) => watchTrend(i),
  'watch-video': ({ id }) => watchVideo(id),
  'stop-watching': stopWatching,
  'copy-text': async () => { if (await copied(state.link.text)) toast('Текст скопирован.'); else toast('Не получилось. Выделите текст пальцем.', true); },
  kept: ({ on }) => { at.kept = on; draw(); },
  keep: async ({ id }) => { const file = watched?.file; if (await act({ do: 'keep', id, file })) { stopWatching(); toast('Принято.'); } },
  unkeep: async ({ id }) => { if (await act({ do: 'unkeep', id })) stopWatching(); },
  redo: ({ id }) => {
    $('over').querySelector('video')?.pause();
    sheet(`<b>Что переделать?</b><textarea id="note" aria-label="Что переделать" placeholder="Например: Леон улыбается слишком рано. Пусть сначала отведёт взгляд."></textarea>
      <button class="row m s" ${go('voice')} data-into="note">${ic('mic')}Можно сказать голосом</button>
      <div class="m s">Claude поправит промпт и покажет его вам. Новая генерация начнётся только после вашего «Запустить». Старое останется в папке ролика.</div>
      <div class="row"><button class="b" ${go('close')}>Отмена</button><button class="b r" ${go('send-redo', { id })}>Переделать</button></div>`);
  },
  'send-redo': async ({ id }) => {
    const note = $('note').value.trim();
    if (!note) { toast('Напишите или скажите, что переделать.', true); return; }
    if (await act({ do: 'redo', id, note })) { shut(); stopWatching(); at.tab = 'films'; at.room = true; $('main').fresh = true; draw(); }
  },
  edit: ({ id }) => {
    const card = state.chat.cards.find((held) => held.id === id);
    if (!card) return;
    sheet(`<b>${esc(card.name)}</b><textarea id="card" style="min-height:45dvh" aria-label="Текст карточки">${esc(card.text)}</textarea>
      <div class="row"><button class="b" ${go('close')}>Отмена</button><button class="b r" ${go('save-card', { id })}>Сохранить</button></div>`);
  },
  'save-card': async ({ id }) => { if (await act({ do: 'edit', id, text: $('card').value })) shut(); },
  prepare: async () => {
    const cards = state.chat.cards.length;
    if (cards && !(await ask('Подготовить заново?', 'Claude напишет карточки этого шага ещё раз. Готовое останется.', 'Подготовить'))) return;
    act({ do: 'prepare' });
  },
  with: withSheet,
  choose: async (order) => { if (await tell({ do: 'choose', ...order })) { await fresh(); withSheet(); } },
  remove: async ({ id, name }) => { if (await ask('Убрать из очереди?', `«${name}» не будет генерироваться. Готовые файлы останутся.`, 'Убрать')) act({ do: 'remove', id }); },
  voice: (_, button) => voice(button.dataset.into),
  ...AFAR,
  ...REELS,
};
document.addEventListener('click', async (event) => {
  const button = event.target.closest('[data-go]');
  if (!button || button.disabled) return;
  // Pressed twice is meant once.
  button.disabled = true;
  try { await GO[button.dataset.go](JSON.parse(button.dataset.with || '{}'), button); } finally { button.disabled = false; }
});

function grow(box) { if (box.id !== 'words') return; box.style.height = 'auto'; box.style.height = `${Math.min(box.scrollHeight, 132)}px`; }
$('words').addEventListener('input', (event) => grow(event.target));
$('ask').addEventListener('submit', async (event) => {
  event.preventDefault();
  const box = $('words');
  const text = box.value.trim();
  if (!text) return;
  $('main').fresh = true;
  const names = sent.map((one) => one.name);
  if (await act({ do: 'ask', text, photos: names })) { box.value = ''; sent = []; grow(box); draw(); }
});

/// On the iPhone's home screen the page begins under the clock, but is told a
/// height without the clock's: as much stays empty below the tabs.
function fill() {
  const page = document.documentElement.style;
  const clock = parseFloat(getComputedStyle($('head')).paddingTop) - 12;
  const upright = window.matchMedia('(orientation: portrait)').matches;
  const less = window.screen.height - window.innerHeight;
  const short = navigator.standalone === true && upright && clock > 0 && less > 0 && less <= clock + 2;
  if (short) page.setProperty('--full', `${window.screen.height}px`);
  else if (!upright || less <= 0) page.removeProperty('--full');
}
fill();
window.addEventListener('resize', fill);
window.addEventListener('pageshow', fill);

if ('serviceWorker' in navigator && window.isSecureContext) navigator.serviceWorker.register('/sw.js').catch(() => {});
enter();
