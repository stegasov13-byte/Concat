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
const TABS = [['trends', 'Тренды', 'trend'], ['chat', 'Чат', 'chat'], ['queue', 'Очередь', 'queue'], ['videos', 'Видео', 'film']];
const at = { tab: 'trends', kept: false, study: false };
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
      const yes = await ask('Это платно', said.text, 'Согласен');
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
  drawHead();
  const main = $('main');
  const low = main.scrollHeight - main.scrollTop - main.clientHeight < 80;
  const html = { trends: drawTrends, chat: drawChat, queue: drawQueue, videos: drawVideos }[at.tab]();
  const changed = put(main, html);
  if (at.tab === 'chat' && changed && (low || main.fresh)) main.scrollTop = main.scrollHeight;
  main.fresh = false;
  const chat = at.tab === 'chat' && state.project;
  $('ask').hidden = !chat;
  put($('steps-foot'), chat ? drawStepFoot() : '');
  const toWatch = state.videos.filter((video) => !video.accepted).length;
  const marks = { queue: state.queue.need ? '!' : '', videos: toWatch || '' };
  put($('tabs'), TABS.map(([id, name, mark]) => `<button class="${at.tab === id ? 'on' : ''}" ${go('tab', { id })}>${ic(mark)}${name}${marks[id] ? `<i>${marks[id]}</i>` : ''}</button>`).join(''));
}

function drawHead() {
  const air = `<span class="on-air ${misses ? 'off' : ''}"><i></i>${misses ? 'нет связи' : 'Mac на связи'}</span>`;
  let html = '';
  if (at.tab === 'chat') {
    const chat = state.chat;
    html = `<div class="h"><div><b class="small">${esc(state.project || 'Чат')}</b><div class="m s">${state.project ? 'проект, открытый на Mac' : 'на Mac не открыт проект'}</div></div>${air}</div>`;
    if (state.project) {
      html += `<div class="chips">${chat.steps.map((step, i) => `<button class="${i === chat.view ? 'on' : ''} ${step.accepted ? 'past' : ''}" ${go('do', { do: 'view', step: i })}>${step.accepted ? ic('ok') : ''}${esc(step.name)}</button>`).join('')}</div>`;
    }
  } else if (at.tab === 'trends' && at.study) {
    html = `<div class="h"><button aria-label="Назад" ${go('leave-study')}>${ic('back')}</button><b class="small">Разбор ролика</b>${air}</div>`;
  } else {
    html = `<div class="h"><b>${{ trends: 'Тренды', queue: 'Очередь', videos: 'Готовые видео' }[at.tab]}</b>${air}</div>`;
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

const CARD = ['ждёт вас', 'делается', 'готово', 'не вышло'];
function drawChat() {
  const chat = state.chat;
  if (!state.project) return '<div class="k">Откройте проект на Mac или сделайте новый из разбора тренда. Тогда здесь будет тот же чат, что в программе.</div>';
  let html = '';
  if (chat.signedOut) html += '<div class="need"><div class="row w"><span class="t">Нужны вы на Mac</span></div><div>Claude просит войти в аккаунт. Это делается только на Mac: Настройки, Аккаунты.</div></div>';
  if (chat.skills && chat.skills.length) html += `<div class="m s">Скиллы в этом чате: ${esc(chat.skills.join(', '))}</div>`;
  if (chat.sheet) html += `<details class="k"><summary class="t">Что уже готово в этом шаге</summary><div class="pre s">${esc(chat.sheet)}</div></details>`;
  if (!chat.said.length) html += '<div class="k m">На этом шаге разговора ещё не было. Напишите Claude, что нужно.</div>';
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
  const voice = chat.view === 3;
  return `<div class="k"><div class="row"><span class="t grow">${esc(card.name)}</span><span class="s ${['m', 'l', 'g', 'w'][card.state]}">${card.seconds ? `${card.seconds} с, ` : ''}${card.taken ? 'принято' : CARD[card.state]}</span></div>
    ${card.why ? `<div class="s w">${esc(card.why)}</div>` : ''}
    <div class="s clamp" style="-webkit-line-clamp:4">${esc(card.text)}</div>
    ${card.files.length && chat.view !== 4 && !voice ? `<div class="pics">${card.files.map((file, i) => `<button class="${i === card.chosen ? 'on' : ''}" aria-label="Картинка ${i + 1}" ${go('do', { do: 'picture', id: card.id, index: i })}><img alt="" loading="lazy" src="/file/${esc(file)}"></button>`).join('')}</div>` : ''}
    ${card.files.length && voice ? `<audio controls preload="none" style="width:100%" src="/file/${esc(card.files[card.chosen] || card.files[0])}"></audio>` : ''}
    ${open ? `<div class="s ${card.cost ? 'w' : 'm'}">${card.cost ? `Платно: ${esc(card.cost)}. Перед отправкой спрошу ещё раз.` : 'Бесплатно'}</div>
      <div class="row"><button class="b low" ${go('edit', { id: card.id })}>Изменить</button><button class="b r low" ${go('do', { do: 'approve', id: card.id })}>${voice ? 'Озвучить' : 'Сгенерировать'}</button></div>`
    : card.state === 1 ? '<div class="pb"><i></i></div>' : card.taken || !card.files.length ? '' : `<button class="b r low wide" ${go('do', { do: 'keep', id: card.id, file: card.files[card.chosen] })}>Принять</button>`}</div>`;
}

function drawStepFoot() {
  const chat = state.chat;
  let html = '';
  if (chat.hasCards) {
    html += `<div class="row" style="margin-bottom:8px"><button class="b low" ${chat.thinking ? 'disabled' : ''} ${go('prepare')}>${chat.cards.length ? 'Подготовить заново' : 'Подготовить карточки'}</button>${chat.open > 1 ? `<button class="b low" ${go('do', { do: 'approve-all' })}>Запустить все ${chat.open}</button>` : ''}<button class="b low fit" aria-label="Чем делать" ${go('with')}>Чем делать</button></div>`;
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
  if (!state.project) return '<div class="k">На Mac не открыт проект. Здесь видны видео открытого проекта.</div>';
  const fresh = state.videos.filter((video) => !video.accepted);
  const kept = state.videos.filter((video) => video.accepted);
  const shown = at.kept ? kept : fresh;
  return `<div class="seg"><button class="${at.kept ? '' : 'on'}" ${go('kept', { on: false })}>Проверить ${fresh.length}</button><button class="${at.kept ? 'on' : ''}" ${go('kept', { on: true })}>Принятые ${kept.length}</button></div>
    ${shown.length ? `<div class="grid">${shown.map((video) => `<button ${go('watch-video', { id: video.id })}><video class="i" muted playsinline preload="metadata" src="/file/${esc(video.file)}#t=0.5"></video><div class="t" style="margin-top:7px">${esc(video.name)}</div><div class="s ${video.accepted ? 'g' : 'l'}">${video.seconds ? `${video.seconds} с, ` : ''}${video.accepted ? 'принято' : 'новое'}</div></button>`).join('')}</div>` : `<div class="k m">${at.kept ? 'Принятых видео ещё нет.' : 'Новых видео нет.'}</div>`}
    <div class="m s">Проект «${esc(state.project)}»</div>`;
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
  const show = () => { $('big').style.visibility = video.paused ? 'visible' : 'hidden'; };
  let held = false;
  video.addEventListener('play', show);
  video.addEventListener('pause', show);
  video.addEventListener('loadedmetadata', () => { $('all').textContent = clock(video.duration); });
  video.addEventListener('timeupdate', () => {
    $('now').textContent = clock(video.currentTime);
    if (!held && video.duration) $('seek').value = (video.currentTime / video.duration) * 1000;
  });
  $('seek').addEventListener('input', () => { held = true; if (video.duration) video.currentTime = ($('seek').value / 1000) * video.duration; });
  $('seek').addEventListener('change', () => { held = false; });
  video.addEventListener('error', () => {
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
      ? `<div class="row"><span class="g grow">Принято</span><button class="b" ${go('unkeep', { id })}>Вернуть на проверку</button></div>`
      : `<div class="row"><button class="b" ${go('redo', { id })}>Переделать</button><button class="b r" ${go('keep', { id })}>${ic('ok')}Принять</button></div>`,
  });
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
    <div><div class="m s" style="margin-bottom:6px">Сколько роликов</div><div class="seg">${trends.tops.map((n, i) => `<button class="${i === top ? 'on' : ''}" ${go('wish', { top: i, span })}>${n}</button>`).join('')}</div></div>
    <div><div class="m s" style="margin-bottom:6px">За какой срок</div><div class="seg">${trends.spans.map((name, i) => `<button class="${i === span ? 'on' : ''}" ${go('wish', { top, span: i })}>${esc(name)}</button>`).join('')}</div></div>
    <button class="b r wide" ${go('price', { top, span })}>Дальше</button>`);
}

const GO = {
  again: () => (state ? poll() : enter()),
  close: shut,
  tab: ({ id }) => { at.tab = id; $('main').fresh = true; $('main').scrollTop = 0; draw(); },
  do: (order) => act(order),
  search: () => searchSheet(state.trends.top, state.trends.span),
  wish: ({ top, span }) => searchSheet(top, span),
  price: async ({ top, span }) => {
    // The price is the Mac's word, for just this wish.
    if (!(await act({ do: 'wish', top, span }))) return;
    let trends;
    try { trends = (await call('/api/state?v=')).state.trends; } catch { toast('Mac не ответил.', true); return; }
    sheet(`<b>Поиск платный</b><div class="price"><div>до ${esc(trends.price)} $</div><div class="m s">${trends.tops[trends.top]} роликов, ${esc(trends.spans[trends.span]).toLowerCase()}</div></div>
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
    if (await act({ do: 'film' })) { at.study = false; at.tab = 'chat'; $('main').fresh = true; draw(); }
  },
  'watch-trend': ({ i }) => watchTrend(i),
  'watch-video': ({ id }) => watchVideo(id),
  'stop-watching': stopWatching,
  kept: ({ on }) => { at.kept = on; draw(); },
  keep: async ({ id }) => { const file = watched?.file; if (await act({ do: 'keep', id, file })) { stopWatching(); toast('Принято.'); } },
  unkeep: async ({ id }) => { if (await act({ do: 'unkeep', id })) stopWatching(); },
  redo: ({ id }) => {
    $('over').querySelector('video')?.pause();
    sheet(`<b>Что переделать?</b><textarea id="note" aria-label="Что переделать" placeholder="Например: Леон улыбается слишком рано. Пусть сначала отведёт взгляд."></textarea>
      <button class="row m s" ${go('voice')} data-into="note">${ic('mic')}Можно сказать голосом</button>
      <div class="m s">Claude поправит промпт и покажет его вам. Новая генерация начнётся только после вашего «Сгенерировать». Старое видео останется.</div>
      <div class="row"><button class="b" ${go('close')}>Отмена</button><button class="b r" ${go('send-redo', { id })}>Переделать</button></div>`);
  },
  'send-redo': async ({ id }) => {
    const note = $('note').value.trim();
    if (!note) { toast('Напишите или скажите, что переделать.', true); return; }
    if (await act({ do: 'redo', id, note })) { shut(); stopWatching(); at.tab = 'chat'; $('main').fresh = true; draw(); }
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
  with: () => {
    const chat = state.chat;
    const list = (title, what, names, chosen) => (names.length ? `<div><div class="m s" style="margin-bottom:6px">${title}</div>${names.map((name, index) => `<button class="b ${index === chosen ? 'r' : ''}" style="width:100%;margin-bottom:6px" ${go('choose', { what, index })}>${esc(name)}</button>`).join('')}</div>` : '');
    sheet(`<b>Чем делать</b>${chat.view === 4 ? list('Сеть для видео', 'network', chat.networks, chat.network) : chat.view === 3 ? '' : list('Сеть для картинок', 'photo', chat.photos, chat.photo)}${list('Аккаунт', 'account', chat.accounts, chat.account)}<div class="m s">Платно или бесплатно и предел цены выбираются на Mac.</div>`);
  },
  choose: async (order) => { if (await act({ do: 'choose', ...order })) shut(); },
  remove: async ({ id, name }) => { if (await ask('Убрать из очереди?', `«${name}» не будет генерироваться. Готовые файлы останутся.`, 'Убрать')) act({ do: 'remove', id }); },
  voice: (_, button) => voice(button.dataset.into),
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
  if (await act({ do: 'ask', text })) { box.value = ''; grow(box); }
});

if ('serviceWorker' in navigator && window.isSecureContext) navigator.serviceWorker.register('/sw.js').catch(() => {});
enter();
