applyLang();
const T = window.__TAURI__;
const invoke = T ? T.core.invoke : async () => { throw new Error('нет связи с приложением'); };
const fileUrl = (p) => T.core.convertFileSrc(p);
const $ = (id) => document.getElementById(id);

// ---------- данные таймлайна ----------
// Сегменты идут подряд без разрывов по "виртуальной" шкале v (секунды записи).
// Позиции воспроизведения и выделения хранятся в реальном времени (мс), чтобы
// не съезжать, когда старые сегменты удаляются из кэша.
let segs = [];
let total = 0;
let view = { a: 0, b: 1 };
let playMs = null, inMs = null, outMs = null;
let status = { recording: false };
let marks = { inactive: [], marks: [] };
let cfg = null;
// Повтор доигрывает до этого момента и замирает на последнем кадре игры.
let stopAtMs = null;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function rebuild(list) {
  const oldFirst = segs[0];
  const wasFull = !segs.length || (view.a <= 0.001 && view.b >= total - 0.001);
  const wasAtEnd = view.b >= total - 0.001;
  const oldTotal = total;
  let v = 0, prevEnd = null;
  for (const s of list) {
    s.span = s.span || s.dur;
    s.end_ms = s.start_ms + s.span * 1000;
    s.v = v;
    s.newSession = prevEnd === null || s.start_ms - prevEnd > 3000;
    prevEnd = s.end_ms;
    v += s.dur;
  }
  // Если из начала кэша удалили сегменты, сдвигаем окно просмотра на ту же величину.
  let shift = 0;
  if (oldFirst && list.length) {
    const same = list.find((s) => s.path === oldFirst.path);
    shift = same ? same.v : -1;
  }
  segs = list;
  total = v;
  if (wasFull || shift < 0) {
    view = { a: 0, b: Math.max(total, 1) };
  } else {
    view.a += shift; view.b += shift;
    if (wasAtEnd && total > oldTotal) { const w = view.b - view.a; view.b = total; view.a = Math.max(0, total - w); }
  }
  $('empty').classList.toggle('hidden', segs.length > 0);
  if (playMs === null && segs.length) seekMs(segs[segs.length - 1].start_ms);
  draw();
}

function locate(ms) {
  for (let i = 0; i < segs.length; i++) {
    const s = segs[i];
    if (ms < s.start_ms) return { i, off: 0, ms: s.start_ms };
    if (ms < s.end_ms) return { i, off: ((ms - s.start_ms) / 1000) * (s.dur / s.span), ms };
  }
  if (!segs.length) return null;
  const i = segs.length - 1;
  return { i, off: Math.max(0, segs[i].dur - 0.05), ms: segs[i].end_ms };
}
function msToV(ms) {
  const l = locate(ms);
  return l ? segs[l.i].v + l.off : 0;
}
function vToMs(v) {
  for (const s of segs) if (v < s.v + s.dur) return s.start_ms + Math.max(0, v - s.v) * (s.span / s.dur) * 1000;
  return segs.length ? segs[segs.length - 1].end_ms : 0;
}

// ---------- плеер: два видео для перехода между сегментами без паузы ----------
const vids = [$('va'), $('vb')];

// Окно собрано на браузерном движке. Его стандартные меню, панель управления видео и
// горячие клавиши (обновить, печать, сохранить, масштаб страницы) здесь не нужны.
window.addEventListener('contextmenu', (e) => e.preventDefault());
for (const v of vids) {
  v.controls = false;
  v.disablePictureInPicture = true;
  v.disableRemotePlayback = true;
  v.setAttribute('controlslist', 'nodownload nofullscreen noremoteplayback noplaybackrate');
}
window.addEventListener('keydown', (e) => {
  const k = e.code;
  const browserKey = k === 'F5' || k === 'F7' || k === 'F3' || k === 'F12'
    || (e.ctrlKey && ['KeyR', 'KeyP', 'KeyS', 'KeyF', 'KeyG', 'KeyU', 'KeyJ', 'KeyH', 'Equal', 'Minus', 'Digit0', 'NumpadAdd', 'NumpadSubtract'].includes(k))
    || (e.altKey && (k === 'ArrowLeft' || k === 'ArrowRight'));
  if (browserKey) e.preventDefault();
}, true);
window.addEventListener('wheel', (e) => { if (e.ctrlKey) e.preventDefault(); }, { passive: false, capture: true });
let act = 0, curPath = null, nextPath = null, playing = false, pendingSeek = null;
const A = () => vids[act], S = () => vids[1 - act];
const segByPath = (p) => segs.findIndex((s) => s.path === p);

function showActive() {
  vids[act].classList.add('on');
  vids[1 - act].classList.remove('on');
  vids[1 - act].pause();
}

function seekMs(ms) {
  const l = locate(ms);
  if (!l) return;
  playMs = l.ms;
  const seg = segs[l.i], v = A();
  if (curPath !== seg.path) {
    curPath = seg.path; nextPath = null; pendingSeek = null;
    v.dataset.t = l.off;
    v.src = fileUrl(seg.path);
    v.addEventListener('loadedmetadata', () => {
      v.currentTime = +v.dataset.t || 0;
      if (playing) v.play().catch(() => {});
    }, { once: true });
  } else if (v.readyState >= 1) {
    if (v.seeking) pendingSeek = l.off; else v.currentTime = l.off;
  } else {
    v.dataset.t = l.off;
  }
  draw();
}

for (const v of vids) {
  v.addEventListener('seeked', () => {
    if (v === A() && pendingSeek !== null) { const t = pendingSeek; pendingSeek = null; v.currentTime = t; }
  });
  v.addEventListener('ended', () => {
    if (v !== A()) return;
    const i = segByPath(curPath);
    const next = i >= 0 ? segs[i + 1] : null;
    if (!next) { setPlaying(false); return; }
    if (nextPath === next.path && S().readyState >= 2) {
      act = 1 - act; curPath = next.path; nextPath = null;
      showActive();
      A().play().catch(() => {});
    } else {
      seekMs(next.start_ms);
    }
  });
  v.addEventListener('error', () => { if (v === A() && v.src) toast('Не удалось открыть сегмент записи', true); });
}

function setPlaying(on) {
  playing = on && segs.length > 0;
  $('btnPlay').textContent = playing ? '❚❚' : '▶';
  if (playing) {
    if (playMs !== null && playMs >= segs[segs.length - 1].end_ms - 200) seekMs(segs[0].start_ms);
    A().play().catch(() => {});
  } else {
    A().pause();
    stopAtMs = null;
  }
}

function setSpeed(rate) {
  for (const v of vids) { v.defaultPlaybackRate = rate; v.playbackRate = rate; }
  $('speed').value = String(rate);
}

// Покадровый шаг: dir = -1 или 1.
function stepFrame(dir) {
  if (playMs === null) return;
  setPlaying(false);
  seekMs(playMs + dir * (1000 / ((cfg && cfg.fps) || 60)));
}

// ---------- увеличение картинки ----------
let zoom = { z: 1, x: 0, y: 0 };
function applyZoom() {
  const st = $('stage'), W = st.clientWidth, H = st.clientHeight;
  zoom.x = Math.min(0, Math.max(W - W * zoom.z, zoom.x));
  zoom.y = Math.min(0, Math.max(H - H * zoom.z, zoom.y));
  for (const v of vids) v.style.transform = `translate(${zoom.x}px, ${zoom.y}px) scale(${zoom.z})`;
  st.classList.toggle('zoomed', zoom.z > 1);
  $('btnZoom').textContent = t('Увеличение ') + dec(Math.round(zoom.z * 10) / 10) + '× ✕';
  $('btnZoom').style.display = zoom.z > 1 ? '' : 'none';
}
function resetZoom() { zoom = { z: 1, x: 0, y: 0 }; applyZoom(); }

function frame() {
  const v = A();
  if (playing && curPath && v.readyState >= 2 && !v.seeking) {
    const i = segByPath(curPath);
    if (i < 0) { setPlaying(false); }
    else {
      playMs = segs[i].start_ms + v.currentTime * (segs[i].span / segs[i].dur) * 1000;
      if (stopAtMs !== null && playMs >= stopAtMs) { setPlaying(false); draw(); requestAnimationFrame(frame); return; }
      const next = segs[i + 1];
      if (next && nextPath !== next.path && v.duration - v.currentTime < 10) {
        nextPath = next.path;
        S().src = fileUrl(next.path);
        S().load();
      }
      // Окно просмотра едет за курсором воспроизведения.
      const pv = msToV(playMs), w = view.b - view.a;
      if (pv > view.b || pv < view.a) { view.a = Math.max(0, pv - w * 0.1); view.b = view.a + w; }
      draw();
    }
  }
  requestAnimationFrame(frame);
}

// ---------- отрисовка таймлайна ----------
const cv = $('tl'), cx = cv.getContext('2d');
const STEPS = [1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 14400, 43200, 86400];
const pad2 = (n) => String(n).padStart(2, '0');
const fmtClock = (ms, sec = true) => {
  const d = new Date(ms);
  return pad2(d.getHours()) + ':' + pad2(d.getMinutes()) + (sec ? ':' + pad2(d.getSeconds()) : '');
};
const fmtDate = (ms) => { const d = new Date(ms); return pad2(d.getDate()) + '.' + pad2(d.getMonth() + 1); };
const fmtDur = (s) => {
  s = Math.max(0, Math.round(s));
  const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60);
  return (h ? h + ':' + pad2(m) : m) + ':' + pad2(s % 60);
};

// Цвет игры на таймлайне: по порядку пресетов в настройках, остальные названия — следом.
const PALETTE = ['#3f7fd9', '#2f9e8f', '#c7803a', '#9a62d6', '#d05a7a', '#6b9e3a', '#c9b23a', '#5aa0c8'];
const UNKNOWN_COLOR = '#3a4660';
const extraNames = [];
function colorFor(name) {
  if (!name) return UNKNOWN_COLOR;
  const presets = cfg ? cfg.presets.map((p) => p.name) : [];
  let i = presets.indexOf(name);
  if (i < 0) {
    if (!extraNames.includes(name)) extraNames.push(name);
    i = presets.length + extraNames.indexOf(name);
  }
  return PALETTE[i % PALETTE.length];
}
// Подписывает каждый сегмент названием игры, которая в это время писалась.
function tagGames() {
  const list = marks.sessions || [];
  let k = 0;
  for (const s of segs) {
    const mid = s.start_ms + (s.end_ms - s.start_ms) / 2;
    while (k < list.length && list[k][1] < mid) k++;
    s.game = k < list.length && list[k][0] - 1500 <= mid ? list[k][2] : null;
  }
}
const dayKey = (ms) => { const d = new Date(ms); return d.getFullYear() * 10000 + d.getMonth() * 100 + d.getDate(); };

function draw() {
  const dpr = window.devicePixelRatio || 1;
  const W = cv.clientWidth, H = cv.clientHeight;
  if (cv.width !== Math.round(W * dpr) || cv.height !== Math.round(H * dpr)) {
    cv.width = Math.round(W * dpr); cv.height = Math.round(H * dpr);
  }
  cx.setTransform(dpr, 0, 0, dpr, 0, 0);
  cx.clearRect(0, 0, W, H);
  const span = Math.max(view.b - view.a, 0.001);
  const X = (v) => ((v - view.a) / span) * W;
  const top = 26, bot = H - 22;

  cx.fillStyle = '#12141a';
  cx.fillRect(0, top, W, bot - top);
  cx.font = '11px "Segoe UI", sans-serif';
  cx.textBaseline = 'middle';

  const step = STEPS.find((s) => (s / span) * W >= 90) || STEPS[STEPS.length - 1];
  const shown = [];
  let tickEnd = -Infinity;
  for (const s of segs) {
    const x0 = X(s.v), x1 = X(s.v + s.dur);
    if (x1 < 0 || x0 > W) continue;
    if (s.game && !shown.includes(s.game)) shown.push(s.game);
    cx.fillStyle = colorFor(s.game);
    // Внутри одной записи сегменты идут вплотную, между записями остаётся тёмный зазор.
    const gap = s.newSession ? 2 : 0;
    cx.fillRect(x0 + gap, top, Math.max(1, x1 - x0 - gap + 0.5), bot - top);
    // Деления по реальному времени.
    cx.fillStyle = '#8b91a1';
    const tz = new Date(s.start_ms).getTimezoneOffset() * 60000;
    let t = Math.ceil((s.start_ms - tz) / (step * 1000)) * step * 1000 + tz;
    for (; t < s.end_ms; t += step * 1000) {
      const x = X(s.v + ((t - s.start_ms) / 1000) * (s.dur / s.span));
      if (x < -40 || x > W + 40) continue;
      cx.fillRect(x, top - 5, 1, 5);
      // Подпись времени пропускается, если наезжает на предыдущую.
      const label = fmtClock(t, step < 60), half = cx.measureText(label).width / 2;
      if (x - half >= tickEnd + 8) {
        cx.textAlign = 'center';
        cx.fillText(label, x, 10);
        tickEnd = x + half;
      }
    }
  }
  // Легенда: какие игры видны на таймлайне.
  let rx = W - 6;
  cx.textAlign = 'right';
  for (const name of shown.slice().reverse()) {
    cx.fillStyle = '#c4c8d2';
    cx.fillText(t(name), rx, H - 10);
    rx -= cx.measureText(t(name)).width + 6;
    cx.fillStyle = colorFor(name);
    cx.fillRect(rx - 9, H - 15, 9, 9);
    rx -= 9 + 14;
  }
  const legendLeft = shown.length ? rx : W;
  // Рамка вокруг каждого дня и его дата.
  cx.strokeStyle = '#e6e8ee';
  cx.lineWidth = 1;
  let labelEnd = -Infinity;
  for (let i = 0; i < segs.length;) {
    const day = dayKey(segs[i].start_ms);
    let j = i;
    while (j + 1 < segs.length && dayKey(segs[j + 1].start_ms) === day) j++;
    const x0 = X(segs[i].v), x1 = X(segs[j].v + segs[j].dur);
    if (x1 > 0 && x0 < W) {
      cx.strokeRect(Math.round(x0) + 1.5, top - 1.5, Math.max(2, Math.round(x1 - x0) - 3), bot - top + 3);
      const lx = Math.max(x0, 0) + 5;
      const text = fmtDate(segs[i].start_ms);
      if (lx >= labelEnd + 10 && x1 - lx > 30 && lx + cx.measureText(text).width < legendLeft - 8) {
        cx.fillStyle = '#e6e8ee';
        cx.textAlign = 'left';
        cx.fillText(text, lx, H - 10);
        labelEnd = lx + cx.measureText(text).width;
      }
    }
    i = j + 1;
  }
  // Отрезки, когда игра не была на переднем плане: затемнены.
  cx.fillStyle = 'rgba(12, 13, 17, .68)';
  for (const [a, b] of marks.inactive) {
    if (!segs.length || b < segs[0].start_ms) continue;
    const x0 = X(msToV(a)), x1 = X(msToV(b));
    if (x1 < 0 || x0 > W || x1 - x0 < 0.5) continue;
    cx.fillRect(x0, top, x1 - x0, bot - top);
  }
  // Отрезки выбранного окна игры: яркая полоса вдоль нижнего края.
  cx.fillStyle = '#ffd166';
  for (const [a, b] of winRanges) {
    if (!segs.length || b < segs[0].start_ms || a > segs[segs.length - 1].end_ms) continue;
    const x0 = X(msToV(a)), x1 = X(msToV(b));
    if (x1 < 0 || x0 > W) continue;
    cx.fillRect(x0, bot - 5, Math.max(2, x1 - x0), 5);
  }
  // Смены окна игры: короткие штрихи у нижнего края. Название видно при наведении.
  cx.fillStyle = 'rgba(255, 255, 255, .75)';
  let lastTick = -Infinity;
  for (const [m] of marks.switches || []) {
    if (!segs.length || m < segs[0].start_ms || m > segs[segs.length - 1].end_ms) continue;
    const x = X(msToV(m));
    if (x < 0 || x > W || x - lastTick < 4) continue;
    cx.fillRect(x, bot - 7, 1, 7);
    lastTick = x;
  }
  // Метки: горячей клавишей в игре или правой кнопкой по таймлайну.
  cx.fillStyle = '#ff6b9d';
  for (const m of marks.marks) {
    if (!segs.length || m < segs[0].start_ms || m > segs[segs.length - 1].end_ms) continue;
    const x = X(msToV(m));
    if (x < -8 || x > W + 8) continue;
    cx.beginPath(); cx.moveTo(x - 5, top - 9); cx.lineTo(x + 5, top - 9); cx.lineTo(x, top); cx.fill();
    cx.fillRect(x - 0.5, top, 1, bot - top);
  }
  if (inMs !== null || outMs !== null) {
    const a = inMs !== null ? X(msToV(inMs)) : null, b = outMs !== null ? X(msToV(outMs)) : null;
    if (a !== null && b !== null) {
      cx.fillStyle = 'rgba(255, 196, 64, .28)';
      cx.fillRect(a, top, b - a, bot - top);
    }
    cx.fillStyle = '#ffc440';
    if (a !== null) cx.fillRect(a - 1, top - 4, 2, bot - top + 8);
    if (b !== null) cx.fillRect(b - 1, top - 4, 2, bot - top + 8);
  }
  if (playMs !== null && segs.length) {
    const x = X(msToV(playMs));
    cx.fillStyle = '#fff';
    cx.fillRect(x - 1, top - 8, 2, bot - top + 12);
  }

  const ok = inMs !== null && outMs !== null && outMs - inMs >= 500;
  // Под таймлайном: подсказка, а когда отрезок выделен — его длительность.
  $('hint').textContent = ok
    ? t('Продолжительность клипа: ') + fmtDur(msToV(outMs) - msToV(inMs))
    : t('Для клипа зажми Shift, для отмены Esc');
  $('btnSave').disabled = !ok;
}

function clampView() {
  const max = Math.max(total, 1);
  let w = Math.min(Math.max(view.b - view.a, 2), max);
  let a = Math.min(Math.max(view.a, 0), max - w);
  view = { a, b: a + w };
}

// ---------- мышь и клавиатура ----------
const xToV = (e) => {
  const r = cv.getBoundingClientRect();
  return view.a + ((e.clientX - r.left) / r.width) * (view.b - view.a);
};
let drag = null;
cv.addEventListener('mousedown', (e) => {
  if (!segs.length || e.button !== 0) return;
  const v = Math.min(Math.max(xToV(e), 0), total);
  stopAtMs = null;
  if (e.shiftKey) { drag = { sel: v }; inMs = outMs = vToMs(v); }
  else { drag = { seek: true }; seekMs(vToMs(v)); }
  draw();
});
window.addEventListener('mousemove', (e) => {
  if (!drag) return;
  const v = Math.min(Math.max(xToV(e), 0), total);
  if (drag.seek) seekMs(vToMs(v));
  else { inMs = vToMs(Math.min(drag.sel, v)); outMs = vToMs(Math.max(drag.sel, v)); draw(); }
});
window.addEventListener('mouseup', () => { drag = null; });
// Правая кнопка ставит метку в этом месте, а по готовой метке убирает её.
cv.addEventListener('contextmenu', async (e) => {
  if (!segs.length) return;
  const r = cv.getBoundingClientRect(), x = e.clientX - r.left;
  const xOf = (m) => ((msToV(m) - view.a) / (view.b - view.a)) * r.width;
  const near = marks.marks.find((m) => Math.abs(xOf(m) - x) <= 6);
  const ms = near !== undefined ? near : Math.round(vToMs(Math.min(Math.max(xToV(e), 0), total)));
  try { marks.marks = await invoke('set_mark', { ms, add: near === undefined }); showMarkBox(); draw(); }
  catch (err) { toast('' + err, true); }
});
cv.addEventListener('mousemove', (e) => {
  if (drag || !segs.length) { hidePeek(); return; }
  const ms = vToMs(Math.min(Math.max(xToV(e), 0), total));
  // Окно игры, которое было активным в этот момент, если сеанс тот же.
  const s = sessionAt(ms);
  let name = '';
  if (s) for (const [m, title] of marks.switches || []) { if (m > ms) break; if (m >= s[0] - 2500) name = title; }
  $('peekText').textContent = fmtClock(ms) + (name ? ' · ' + winName(name) : '');
  const p = $('peek');
  p.style.left = Math.min(Math.max(e.clientX - 124, 4), window.innerWidth - 252) + 'px';
  p.style.bottom = window.innerHeight - cv.getBoundingClientRect().top + 6 + 'px';
  p.hidden = false;
  clearTimeout(peekTimer);
  peekTimer = setTimeout(() => { peekWant = ms; peekLoad(); }, 120);
});
cv.addEventListener('mouseleave', hidePeek);
cv.addEventListener('mousedown', hidePeek);
cv.addEventListener('wheel', (e) => {
  e.preventDefault();
  const w = view.b - view.a;
  if (e.shiftKey || Math.abs(e.deltaX) > Math.abs(e.deltaY)) {
    const d = ((e.deltaX || e.deltaY) / 600) * w;
    view.a += d; view.b += d;
  } else {
    const p = xToV(e), k = e.deltaY > 0 ? 1.25 : 0.8;
    view.a = p - (p - view.a) * k; view.b = p + (view.b - p) * k;
  }
  clampView(); draw();
}, { passive: false });
window.addEventListener('resize', draw);

function setIn() { if (playMs === null) return; inMs = playMs; if (outMs !== null && outMs <= inMs) outMs = null; draw(); }
function setOut() { if (playMs === null) return; outMs = playMs; if (inMs !== null && inMs >= outMs) inMs = null; draw(); }

window.addEventListener('keydown', (e) => {
  if ($('dlg').open || (e.target.tagName === 'INPUT' && e.target.type !== 'range')) return;
  if (e.code === 'Space') { e.preventDefault(); setPlaying(!playing); }
  else if (e.code === 'KeyI') setIn();
  else if (e.code === 'KeyO') setOut();
  else if (e.code === 'Comma') stepFrame(-1);
  else if (e.code === 'Period') stepFrame(1);
  else if (e.code === 'BracketLeft') markJump(-1);
  else if (e.code === 'BracketRight') markJump(1);
  else if (e.code === 'Escape') { inMs = outMs = null; draw(); }
  else if (e.code === 'ArrowLeft' || e.code === 'ArrowRight') {
    e.preventDefault();
    skip((e.code === 'ArrowLeft' ? -1 : 1) * (e.shiftKey ? 1 : skipStep()));
  }
});

$('btnPlay').onclick = () => setPlaying(!playing);
// Перемотка на заданное число секунд записи.
const skipStep = () => (cfg && cfg.skip_s) || 5;
function skip(seconds) {
  if (playMs === null) return;
  stopAtMs = null;
  seekMs(vToMs(Math.min(Math.max(msToV(playMs) + seconds, 0), total)));
}
function showSkipStep() {
  const n = dec(skipStep());
  $('btnBack').textContent = '« ' + n + t(' с');
  $('btnFwd').textContent = n + t(' с') + ' »';
}
$('btnBack').onclick = () => skip(-skipStep());
$('btnFwd').onclick = () => skip(skipStep());
// После клика кнопка и ползунок отдают фокус, чтобы пробел и стрелки управляли плеером.
document.addEventListener('click', (e) => { const b = e.target.closest('button'); if (b && !$('dlg').open) b.blur(); });
$('vol').addEventListener('change', () => $('vol').blur());
$('btnFit').onclick = () => { view = { a: 0, b: Math.max(total, 1) }; draw(); };
$('btnLatest').onclick = () => toLatest();
$('clipSize').value = localStorage.getItem('clipSize') || '';
$('vol').oninput = () => { for (const v of vids) v.volume = +$('vol').value; };
$('btnPrev').onclick = () => stepFrame(-1);
$('btnNext').onclick = () => stepFrame(1);
$('speed').onchange = () => setSpeed(+$('speed').value);
$('btnZoom').onclick = resetZoom;

// Видео: колесо увеличивает вокруг курсора, перетаскивание двигает, клик ставит на паузу.
let pan = null;
$('stage').addEventListener('wheel', (e) => {
  e.preventDefault();
  const r = $('stage').getBoundingClientRect();
  const px = e.clientX - r.left, py = e.clientY - r.top;
  const nz = Math.min(8, Math.max(1, zoom.z * (e.deltaY > 0 ? 0.8 : 1.25)));
  zoom.x = px - (px - zoom.x) * (nz / zoom.z);
  zoom.y = py - (py - zoom.y) * (nz / zoom.z);
  zoom.z = nz < 1.02 ? 1 : nz;
  applyZoom();
}, { passive: false });
$('stage').addEventListener('mousedown', (e) => {
  if (e.button === 0) pan = { x: e.clientX, y: e.clientY, ox: zoom.x, oy: zoom.y, moved: false };
});
window.addEventListener('mousemove', (e) => {
  if (!pan) return;
  if (Math.abs(e.clientX - pan.x) + Math.abs(e.clientY - pan.y) > 4) pan.moved = true;
  if (pan.moved && zoom.z > 1) { zoom.x = pan.ox + e.clientX - pan.x; zoom.y = pan.oy + e.clientY - pan.y; applyZoom(); }
});
window.addEventListener('mouseup', () => {
  if (pan && !pan.moved) setPlaying(!playing);
  pan = null;
});
$('stage').addEventListener('dblclick', resetZoom);
window.addEventListener('resize', applyZoom);

// ---------- действия ----------
let toastTimer = null;
function toast(text, bad = false, path = null) {
  const box = $('toast');
  box.textContent = tb(text);
  box.className = 'show' + (bad ? ' bad' : '');
  if (path) {
    const b = document.createElement('button');
    b.textContent = t('Показать в папке');
    b.onclick = () => invoke('reveal', { path });
    box.appendChild(b);
  }
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { box.className = ''; }, path ? 9000 : 4500);
}

$('btnSave').onclick = async () => {
  $('btnSave').disabled = true;
  try {
    const maxMb = +$('clipSize').value || null;
    localStorage.setItem('clipSize', $('clipSize').value);
    if (maxMb) { $('btnSave').textContent = t('Сжимаю…'); }
    const path = await invoke('export_clip', { startMs: Math.round(inMs), endMs: Math.round(outMs), maxMb });
    toast('Клип сохранён: ' + path.split('\\').pop(), false, path);
  } catch (e) { toast('Не удалось сохранить клип: ' + e, true); }
  $('btnSave').textContent = t('Сохранить клип');
  draw();
};

$('btnNow').onclick = async () => {
  $('btnNow').disabled = true;
  try {
    await invoke('split_now');
    await new Promise((r) => setTimeout(r, 2500));
    await refresh();
    if (segs.length) { const end = segs[segs.length - 1].end_ms; seekMs(end - 15000); }
  } catch (e) { toast('' + e, true); }
  $('btnNow').disabled = false;
};

$('btnUpdate').onclick = async () => {
  $('btnUpdate').disabled = true;
  toast('Скачиваю обновление, программа перезапустится сама…');
  try { await invoke('install_update'); }
  catch (e) { toast('Не удалось обновить: ' + e, true); $('btnUpdate').disabled = false; }
};
// Тихая проверка новой версии при открытии окна.
async function checkUpdate() {
  try {
    const v = await invoke('check_update');
    if (v) { $('btnUpdate').textContent = t('Обновить до ') + v; $('btnUpdate').style.display = ''; }
  } catch (e) { /* нет сети или релизов ещё нет */ }
}
// ---------- подготовка: OBS и ffmpeg ----------
// Экран закрывает окно, пока чего-то не хватает. Установка идёт в фоне, окно следит за ходом.
const mb = (n) => Math.round(n / 1048576);
let setupWatch = null;
async function watchSetup() {
  try {
    const p = await invoke('setup_status');
    const pct = p.total ? Math.min(100, (p.done / p.total) * 100) : (p.running ? 100 : 0);
    $('setupBar').firstElementChild.style.width = pct + '%';
    $('setupBar').classList.toggle('busy', p.running && !p.total);
    $('setupText').textContent = p.error ? t('Не получилось: ') + tb(p.error)
      : p.running ? tb(p.step) + (p.total ? ' · ' + mb(p.done) + t(' из ') + mb(p.total) + t(' МБ') : '') : '';
    $('btnSetup').disabled = p.running;
    $('btnSetupReport').hidden = !p.error;
    $('btnSetup').textContent = p.error ? t('Повторить') : t('Установить');
    if (p.running) $('setupBar').hidden = false;
    if (!p.running) { clearInterval(setupWatch); setupWatch = null; poll(); }
  } catch (e) { /* приложение ещё запускается */ }
}
// При первом запуске окно спрашивает, куда писать. Поля заполняются один раз.
const needDirs = () => !!cfg && cfg.folders_chosen === false;
function showSetupDirs() {
  const on = needDirs();
  if (on && $('setupDirs').hidden) {
    $('setupCache').value = cfg.cache_dir;
    $('setupClips').value = cfg.clips_dir;
    $('setupSpace').textContent = t('Записи займут до ') + cfg.max_cache_gb + t(' ГБ') + t(', старые удаляются сами');
  }
  $('setupDirs').hidden = !on;
}
for (const b of document.querySelectorAll('[data-pick]')) {
  b.onclick = async () => {
    const picked = await invoke('pick_folder', { start: $(b.dataset.pick).value });
    if (picked) $(b.dataset.pick).value = picked;
  };
}
$('btnSetup').onclick = async () => {
  if (needDirs()) {
    const dirs = { cache_dir: $('setupCache').value.trim(), clips_dir: $('setupClips').value.trim() };
    try {
      for (const path of Object.values(dirs)) await invoke('folder_ok', { path });
      cfg = await invoke('set_config', { cfg: { ...cfg, ...dirs, folders_chosen: true } });
    } catch (e) { $('setupText').textContent = tb(e); return; }
    $('setupText').textContent = '';
    showSetupDirs();
    await poll();
    if ($('setup').hidden) return;
  }
  invoke('setup_run');
  $('btnSetup').disabled = true;
  if (!setupWatch) setupWatch = setInterval(watchSetup, 300);
};
// ---------- сохранённые клипы ----------
const mbText = (n) => (n >= 1073741824 ? dec((n / 1073741824).toFixed(1)) + t(' ГБ') : Math.max(1, Math.round(n / 1048576)) + t(' МБ'));
async function showClips() {
  const list = await invoke('list_clips');
  const rows = list.map((c) => {
    const row = document.createElement('div');
    row.className = 'clip';
    const dot = document.createElement('i');
    dot.style.background = colorFor(c.game || null);
    const game = document.createElement('b');
    game.textContent = c.game || t('Клип');
    const when = document.createElement('span');
    when.textContent = fmtDate(c.start_ms) + ' ' + fmtClock(c.start_ms, false);
    const len = document.createElement('span');
    len.textContent = c.dur ? fmtDur(c.dur) : '';
    const size = document.createElement('span');
    size.textContent = mbText(c.size);
    const btn = (text, title, fn) => { const b = document.createElement('button'); b.type = 'button'; b.textContent = text; b.title = title; b.onclick = fn; return b; };
    row.append(dot, game, when, len, size,
      btn('▶', t('Открыть'), () => invoke('open_clip', { path: c.path }).catch((e) => toast('' + e, true))),
      btn('…', t('Показать в папке'), () => invoke('reveal', { path: c.path })),
      btn('✕', t('В корзину'), async () => {
        try { await invoke('delete_clip', { path: c.path }); row.remove(); if (!$('clipList').children.length) showClips(); }
        catch (e) { toast('' + e, true); }
      }));
    return row;
  });
  if (!rows.length) { const empty = document.createElement('div'); empty.className = 'none'; empty.textContent = t('Клипов пока нет'); rows.push(empty); }
  $('clipList').replaceChildren(...rows);
}
$('btnClips').onclick = async () => { await showClips(); $('clipsDlg').showModal(); };
$('btnClipsClose').onclick = () => $('clipsDlg').close();
$('btnClipsFolder').onclick = async () => invoke('reveal', { path: (await invoke('get_config')).clips_dir });

// ---------- поиск по окнам игры ----------
// Движок запоминает, какое окно игры было активным (в EVE это персонаж). Здесь можно выбрать
// окно и ходить по отрезкам, где оно было на экране. В списке окна той игры, на которой
// стоит воспроизведение, по убыванию времени на экране.
const winName = (title) => title.replace(/^EVE - /, '').replace(/ [-–—] (Google Chrome|Mozilla Firefox|Microsoft\u200b? Edge|Opera|Discord)$/, '');
const sessionAt = (ms) => (marks.sessions || []).find((x) => ms >= x[0] - 2500 && ms <= x[1] + 2500);
let winRanges = [], winPick = '', winItems = [];
function buildWindows() {
  const sw = marks.switches || [];
  const all = [];
  for (let i = 0; i < sw.length; i++) {
    const s = sessionAt(sw[i][0]);
    let end = i + 1 < sw.length ? sw[i + 1][0] : Infinity;
    if (s) end = Math.min(end, s[1]);
    if (end === Infinity) end = Date.now();
    if (end - sw[i][0] > 500) all.push([sw[i][0], end, winName(sw[i][1]), s ? s[2] : '']);
  }
  const here = playMs !== null ? sessionAt(playMs) : null;
  const sum = new Map();
  for (const [a, b, n, g] of all) {
    if (here && g !== here[2]) continue;
    sum.set(n, (sum.get(n) || 0) + (b - a));
  }
  winItems = [...sum.entries()].sort((x, y) => y[1] - x[1]);
  if (winPick && !all.some((r) => r[2] === winPick)) winPick = '';
  winRanges = winPick ? all.filter((r) => r[2] === winPick).map((r) => [r[0], r[1]]) : [];
  $('winBox').hidden = winItems.length < 2 && !winPick;
  $('btnWin').textContent = winPick || t('Окна');
  $('btnWin').classList.toggle('picked', !!winPick);
  $('btnWinPrev').hidden = $('btnWinNext').hidden = !winPick;
}
function pickWindow(name) {
  winPick = name;
  $('winPop').hidden = true;
  buildWindows();
  draw();
  if (winRanges.length) winJump(1, true);
}
function showWinList() {
  const q = $('winSearch').value.trim().toLowerCase();
  const row = (name, label, ms) => {
    const b = document.createElement('button');
    b.type = 'button';
    if (name === winPick) b.className = 'on';
    b.title = label;
    const s = document.createElement('span');
    s.textContent = label;
    b.append(s);
    if (ms) { const d = document.createElement('em'); d.textContent = fmtDur(ms / 1000); b.append(d); }
    b.onclick = () => pickWindow(name);
    return b;
  };
  const rows = q ? [] : [row('', t('Все окна'), 0)];
  for (const [n, ms] of winItems) if (!q || n.toLowerCase().includes(q)) rows.push(row(n, n, ms));
  $('winList').replaceChildren(...rows);
}
$('btnWin').onclick = () => {
  const p = $('winPop');
  p.hidden = !p.hidden;
  if (p.hidden) return;
  buildWindows();
  $('winSearch').value = '';
  showWinList();
  $('winSearch').focus();
};
$('winSearch').oninput = showWinList;
window.addEventListener('mousedown', (e) => { if (!$('winBox').contains(e.target)) $('winPop').hidden = true; });
function jumpShow(ms) {
  stopAtMs = null; setPlaying(false); seekMs(ms);
  const pv = msToV(ms);
  if (pv < view.a || pv > view.b) { const w = view.b - view.a; view = { a: pv - w * 0.2, b: pv + w * 0.8 }; clampView(); }
  draw();
}
function winJump(dir, first) {
  if (!winRanges.length || playMs === null) return;
  const inCache = winRanges.filter(([a]) => segs.length && a >= segs[0].start_ms - 1000 && a <= segs[segs.length - 1].end_ms);
  if (!inCache.length) { toast(t('Записей с этим окном в кэше нет')); return; }
  let target = dir > 0 ? inCache.find(([a]) => a > playMs + 500) : [...inCache].reverse().find(([a]) => a < playMs - 1500);
  if (first) target = inCache.find(([a, b]) => playMs >= a && playMs < b) || [...inCache].reverse().find(([a]) => a <= playMs) || inCache[0];
  if (target) jumpShow(target[0]);
}
$('btnWinPrev').onclick = () => winJump(-1);
$('btnWinNext').onclick = () => winJump(1);

// ---------- переход по меткам ----------
const marksInCache = () => (segs.length ? marks.marks.filter((m) => m >= segs[0].start_ms && m <= segs[segs.length - 1].end_ms).sort((a, b) => a - b) : []);
function showMarkBox() { $('markBox').hidden = !marksInCache().length; }
function markJump(dir) {
  if (playMs === null) return;
  const list = marksInCache();
  const target = dir > 0 ? list.find((m) => m > playMs + 500) : list.reverse().find((m) => m < playMs - 1500);
  if (target !== undefined) jumpShow(target);
}
$('btnMarkPrev').onclick = () => markJump(-1);
$('btnMarkNext').onclick = () => markJump(1);

// ---------- кадр при наведении на таймлайн ----------
// Отдельный скрытый проигрыватель показывает кадр под курсором. Новый запрос ждёт, пока
// выполнится прошлый, поэтому быстрые движения мыши не копят очередь.
const vp = $('vp');
let peekWant = null, peekBusy = false, peekPath = null, peekTimer = null;
function hidePeek() { clearTimeout(peekTimer); peekWant = null; $('peek').hidden = true; }
function peekLoad() {
  if (peekBusy || peekWant === null) return;
  const l = locate(peekWant);
  peekWant = null;
  if (!l) return;
  const seg = segs[l.i];
  peekBusy = true;
  let over = false;
  const done = (paint) => {
    if (over) return;
    over = true;
    clearTimeout(guard);
    vp.onseeked = vp.onloadedmetadata = vp.onerror = null;
    if (paint && vp.videoWidth) {
      const c = $('peekCv');
      c.height = Math.round((c.width * vp.videoHeight) / vp.videoWidth);
      try { c.getContext('2d').drawImage(vp, 0, 0, c.width, c.height); } catch (e) { /* кадра ещё нет */ }
    }
    peekBusy = false;
    peekLoad();
  };
  const guard = setTimeout(() => done(false), 2500);
  vp.onerror = () => { peekPath = null; done(false); };
  vp.onseeked = () => done(true);
  if (peekPath !== seg.path) {
    peekPath = seg.path;
    vp.onloadedmetadata = () => { vp.currentTime = l.off; };
    vp.src = fileUrl(seg.path);
  } else {
    vp.currentTime = l.off;
  }
}

async function refresh(force = false) {
  // Свёрнутое окно не опрашивает диск.
  if ((document.hidden || !windowShown) && !force) return;
  try {
    applyList(await invoke('list_segments'));
    marks = await invoke('get_marks');
    tagGames();
    buildWindows();
    showMarkBox();
    draw();
  } catch (e) { /* приложение ещё запускается */ }
}

function applyList(list) {
  const sig = (l) => l.map((s) => s.path + s.size).join('|');
  if (sig(list) !== sig(segs)) rebuild(list);
}

// ---------- мгновенный повтор ----------
// handledGameMs — последний момент игры, который уже показан; holdFocusUntil не даёт
// фокусу окна сбить повтор, только что вызванный горячей клавишей.
let handledGameMs = 0, holdFocusUntil = 0, jumping = false;

async function jumpTo(targetMs, waitFresh) {
  if (jumping) return;
  jumping = true;
  const t0 = performance.now();
  try {
    // Ждём, пока закрытый OBS файл с нужным моментом появится в списке.
    while (waitFresh && performance.now() - t0 < 4000) {
      const list = await invoke('list_segments');
      const last = list[list.length - 1];
      if (last && last.start_ms + (last.span || last.dur) * 1000 >= targetMs - 400) { applyList(list); break; }
      await sleep(120);
    }
    await refresh(true);
    if (!segs.length) return;
    const rewind = ((cfg && cfg.rewind_s) ?? 5) * 1000;
    const end = Math.min(targetMs, segs[segs.length - 1].end_ms);
    setPlaying(false);
    seekMs(end - rewind);
    const pv = msToV(end);
    view = { a: pv - 50, b: pv + 10 };
    clampView();
    // Воспроизведение начинается только по кнопке. Запущенное отсюда, оно дойдёт до
    // последнего кадра игры и остановится.
    stopAtMs = end - 50;
    window.lastJump = { target: targetMs, ms: Math.round(performance.now() - t0) };
  } finally { jumping = false; }
}

// Окно скрыто (закрыто крестиком во время записи): ничего не опрашиваем и не играем.
let windowShown = true;

// Показывает последний момент игры: закрывает текущий файл записи и ставит курсор за
// несколько секунд до конца. Вызывается кнопкой "Сейчас" и когда окно открыли заново.
async function toLatest() {
  try {
    const st = await invoke('get_status');
    if (st.recording) { try { await invoke('split_now'); } catch (e) { /* покажем то, что есть */ } }
    const target = st.recording ? (st.last_game_ms || Date.now()) : Number.MAX_SAFE_INTEGER;
    if (st.last_game_ms) handledGameMs = st.last_game_ms;
    await jumpTo(target, st.recording);
  } catch (e) { /* приложение ещё запускается */ }
}

async function onReplay() {
  try {
    const at = await invoke('take_replay');
    if (!at) return;
    handledGameMs = at;
    holdFocusUntil = Date.now() + 60000;
    const st = await invoke('get_status');
    await jumpTo(at, st.recording);
  } catch (e) { /* приложение ещё запускается */ }
}

if (T) {
  T.event.listen('replay', () => { windowShown = true; onReplay(); });
  // Окно показали снова: позиция остаётся там, где её оставили. К свежему моменту ведёт кнопка "Сейчас".
  T.event.listen('opened', () => { windowShown = true; refresh(true); });
  T.event.listen('window-hidden', () => { windowShown = false; setPlaying(false); });
}

async function poll() {
  if (document.hidden || !windowShown) return;
  try {
    status = await invoke('get_status');
    $('dot').className = status.recording ? 'rec' : '';
    // Запись, подхваченная после перезапуска программы, ещё не знает своей игры.
    const game = status.preset && status.preset !== 'Запись' ? status.preset : '';
    $('state').textContent = status.recording ? (status.manual ? t('Запись экрана') : game ? t('Запись: ') + game : t('Идёт запись')) : t('Ожидание');
    $('btnRec').textContent = status.recording ? t('Стоп') : status.starting ? t('Запускаю…') : t('Записать экран');
    $('btnRec').title = status.recording ? t('Остановить запись') : status.starting ? t('Нажми, чтобы отменить') : t('Писать весь экран, пока не остановишь');
    $('btnRec').classList.toggle('on', status.recording);
    if (!status.error && !status.problem && status.encoder === 'x264') {
      status.error = t('Аппаратный кодировщик не найден: запись пойдёт на процессоре и будет его нагружать');
    }
    const trouble = tb(status.error || status.problem || '');
    $('err').textContent = trouble;
    $('err').title = trouble && trouble + t(' — нажми, чтобы открыть проверку');
    $('btnNow').style.display = status.recording ? '' : 'none';
    const missing = !status.obs_installed || !status.ffmpeg;
    $('needObs').hidden = status.obs_installed;
    $('needObsName').textContent = status.obs_old ? t('OBS Studio: обновить с версии ') + status.obs_old : 'OBS Studio';
    $('needFf').hidden = status.ffmpeg;
    showSetupDirs();
    $('setupNeed').hidden = !missing;
    if (!setupWatch) {
      $('setupBar').hidden = !missing;
      $('btnSetup').textContent = missing ? t('Установить') : t('Готово');
    }
    $('setup').hidden = !missing && !setupWatch && !needDirs();
  } catch (e) { $('state').textContent = t('Нет связи с приложением'); }
}

// ---------- запись экрана по кнопке ----------
// Пишет выбранный экран целиком, пока её не остановят. Если монитор один, выбора нет.
async function startRec(m) {
  $('recPop').hidden = true;
  await invoke('set_manual', m ? { on: true, x: m.x, y: m.y } : { on: true });
  poll();
}
$('btnRec').onclick = async () => {
  if (!$('recPop').hidden) { $('recPop').hidden = true; return; }
  if (status.recording || status.starting) { await invoke('set_manual', { on: false }); poll(); return; }
  let list = [];
  try { list = await invoke('list_monitors'); } catch (e) { /* запишется экран с активным окном */ }
  if (list.length < 2) { startRec(list[0]); return; }
  $('recPop').replaceChildren(...list.map((m, i) => {
    const b = document.createElement('button');
    b.textContent = t('Монитор ') + (i + 1) + ' · ' + m.w + '×' + m.h + (m.primary ? ' · ' + t('основной') : '');
    b.onclick = () => startRec(m);
    return b;
  }));
  $('recPop').hidden = false;
};
document.addEventListener('pointerdown', (e) => { if (!$('recBox').contains(e.target)) $('recPop').hidden = true; });

// ---------- настройки ----------
// В окне только то, что человеку действительно нужно менять. Остальные значения лежат в
// файле настроек и при сохранении не трогаются.
const QUALITY = [[8000, t('Экономное · 3 ГБ/час')], [12000, t('Среднее · 4,5 ГБ/час')], [16000, t('Обычное · 6 ГБ/час')], [32000, t('Высокое · 12 ГБ/час')]];
const NUMBERS = ['rewind_s', 'skip_s', 'max_cache_gb', 'save_last_s', 'stop_delay_s'];
const TEXTS = ['cache_dir', 'clips_dir', 'encoder', 'hotkey_replay', 'hotkey_save', 'hotkey_mark'];
const field = (name) => $('form').elements[name];

function fillSelect(sel, options, value) {
  sel.replaceChildren(...options.map(([v, text]) => new Option(text, v)));
  sel.value = String(value);
}

function presetRow(p) {
  const row = document.createElement('div');
  row.className = 'game';
  row.innerHTML = '<input type="checkbox" data-k="enabled" title="' + t('Записывать эту игру') + '">' +
    '<input type="text" data-k="name" placeholder="' + t('Название') + '">' +
    '<input type="text" data-k="exe" placeholder="game.exe">' +
    '<select data-k="q" title="' + t('Качество записи этой игры') + '"></select>' +
    '<button type="button" title="' + t('Удалить') + '">✕</button>';
  const f = (k) => row.querySelector('[data-k="' + k + '"]');
  f('enabled').checked = p.enabled;
  f('name').value = p.name;
  f('exe').value = p.exe.join(', ');
  const own = p.bitrate_kbps || 0;
  const levels = [[0, t('Общее')], ...QUALITY.map(([v, label]) => [v, t(label).split(' · ')[0]])];
  fillSelect(f('q'), levels.some(([v]) => v === own) ? levels : [...levels, [own, own + t(' кбит/с')]], own);
  row.preset = p; // источник и монитор остаются как были
  row.querySelector('button').onclick = () => row.remove();
  return row;
}

function showTab(name) {
  for (const b of $('setNav').children) b.classList.toggle('on', b.dataset.tab === name);
  for (const s of $('form').querySelectorAll('section')) s.hidden = s.dataset.tab !== name;
  if (name === 'games') fillAddGame();
  clearInterval(checkTimer);
  if (name === 'check') { fillChecks(); checkTimer = setInterval(fillChecks, 2000); }
}
// Проверка по пунктам. Пока раздел открыт, она обновляется сама.
let checkTimer = null, checkBusy = false;
async function fillChecks() {
  if (checkBusy) return;
  checkBusy = true;
  try {
    const list = await invoke('diagnose');
    // Строки меняются, только если изменилось содержание: иначе сбивалось бы выделение текста.
    const key = JSON.stringify(list);
    if ($('checks').dataset.key !== key) {
      $('checks').dataset.key = key;
      $('checks').replaceChildren(...list.map((c) => {
        const row = document.createElement('div');
        row.className = 'check ' + c.state;
        const name = document.createElement('span');
        name.textContent = t(c.name);
        const body = document.createElement('div');
        body.textContent = tb(c.text);
        if (c.fix) {
          const fix = document.createElement('p');
          fix.textContent = tb(c.fix);
          body.append(fix);
        }
        row.append(document.createElement('i'), name, body);
        return row;
      }));
    }
  } catch (e) { /* приложение закрывается */ }
  checkBusy = false;
}
async function makeReport() {
  try { await invoke('make_report'); } catch (e) { toast(t('Не удалось собрать отчёт: ') + tb(e), true); }
}
$('btnRecheck').onclick = async () => {
  await invoke('recheck');
  $('btnRecheck').disabled = true;
  setTimeout(() => { $('btnRecheck').disabled = false; fillChecks(); }, 3000);
};
$('btnReport').onclick = makeReport;
$('btnSetupReport').onclick = makeReport;
$('setNav').onclick = (e) => { if (e.target.dataset.tab) showTab(e.target.dataset.tab); };

// Кнопка "Обзор" открывает обычный выбор папки.
for (const b of $('form').querySelectorAll('[data-browse]')) {
  b.onclick = async () => {
    const picked = await invoke('pick_folder', { start: field(b.dataset.browse).value });
    if (picked) field(b.dataset.browse).value = picked;
  };
}

// Горячая клавиша задаётся нажатием, как в OBS. Backspace или Delete очищает поле.
for (const input of $('form').querySelectorAll('input.key')) {
  input.addEventListener('keydown', (e) => {
    if (e.code === 'Tab' || e.code === 'Escape') return;
    e.preventDefault();
    e.stopPropagation();
    if (e.code === 'Backspace' || e.code === 'Delete') { input.value = ''; return; }
    if (['Control', 'Shift', 'Alt', 'Meta'].includes(e.key)) return;
    const key = e.code.startsWith('Key') ? e.code.slice(3) : e.code.startsWith('Digit') ? e.code.slice(5) : e.code;
    const mods = [e.ctrlKey && 'Ctrl', e.altKey && 'Alt', e.shiftKey && 'Shift'].filter(Boolean);
    // Одиночная буква или цифра без модификаторов мешала бы печатать где угодно.
    if (!mods.length && !/^F\d+$/.test(key)) return;
    input.value = [...mods, key].join('+');
  });
}

// Мониторы показываются, только когда их несколько. С основного пишется всегда.
async function fillMonitors() {
  let list = [];
  try { list = await invoke('list_monitors'); } catch (e) { /* блок останется пустым */ }
  if (list.length < 2) { $('monitors').replaceChildren(); return; }
  const main = list.some((m) => m.id === cfg.main_monitor) ? cfg.main_monitor : (list.find((m) => m.primary) || list[0]).id;
  $('monitors').replaceChildren(...list.map((m, i) => {
    const row = document.createElement('div');
    row.className = 'row mon';
    row.dataset.id = m.id;
    const name = document.createElement('span');
    name.textContent = t('Монитор ') + (i + 1) + ' · ' + m.w + '×' + m.h;
    const box = document.createElement('div');
    const lab = document.createElement('label');
    const radio = Object.assign(document.createElement('input'), { type: 'radio', name: 'main_monitor', checked: m.id === main });
    radio.dataset.k = 'main';
    lab.append(radio, ' ' + t('основной'));
    const on = Object.assign(document.createElement('input'), { type: 'checkbox', checked: !(cfg.monitors_off || []).includes(m.id), title: t('Записывать с этого монитора') });
    on.dataset.k = 'on';
    box.append(lab, on);
    row.append(name, box);
    return row;
  }));
  const sync = () => {
    for (const row of $('monitors').children) {
      const on = row.querySelector('[data-k="on"]'), isMain = row.querySelector('[data-k="main"]').checked;
      if (isMain) on.checked = true;
      on.disabled = isMain;
    }
  };
  $('monitors').onchange = sync;
  sync();
}

async function openSettings(tab) {
  if ($('dlg').open) return;
  cfg = await invoke('get_config');
  for (const k of [...NUMBERS, ...TEXTS]) field(k).value = cfg[k];
  field('autostart').checked = cfg.autostart;
  field('lang').value = cfg.lang || 'auto';
  field('mic').checked = !cfg.mute_mic;
  await fillMonitors();
  const quality = QUALITY.some(([v]) => v === cfg.bitrate_kbps) ? QUALITY
    : [...QUALITY, [cfg.bitrate_kbps, t('Своё · ') + cfg.bitrate_kbps + t(' кбит/с')]];
  fillSelect(field('quality'), quality, cfg.bitrate_kbps);
  const rates = [30, 60].includes(cfg.fps) ? [30, 60] : [30, 60, cfg.fps];
  fillSelect(field('fps'), rates.map((v) => [v, String(v)]), cfg.fps);
  $('presets').replaceChildren(...cfg.presets.map(presetRow));
  fillAddGame();
  showTab(tab);
  // Пока открыты настройки, глобальные клавиши отключены, чтобы их можно было ввести заново.
  let busy = [];
  try { busy = await invoke('hotkey_problems'); } catch (e) { /* пометок не будет */ }
  let anyBusy = false;
  for (const k of ['hotkey_replay', 'hotkey_save', 'hotkey_mark']) {
    const bad = !!field(k).value && busy.includes(field(k).value);
    anyBusy = anyBusy || bad;
    field(k).classList.toggle('bad', bad);
    field(k).title = bad ? t('Занята другой программой, выбери другую') : '';
    field(k).onfocus = () => { field(k).classList.remove('bad'); field(k).title = ''; };
  }
  $('setNav').querySelector('[data-tab="keys"]').classList.toggle('warn', anyBusy);
  invoke('pause_hotkeys', { on: true });
  $('dlg').showModal();
}
$('btnSettings').onclick = () => openSettings('general');
$('err').onclick = () => openSettings('check');
$('dlg').addEventListener('close', () => { clearInterval(checkTimer); invoke('pause_hotkeys', { on: false }); });
// Игра добавляется выбором из запущенных сейчас программ; последний пункт — ввод вручную.
async function fillAddGame() {
  const have = new Set([...$('presets').children].flatMap((row) =>
    row.querySelector('[data-k="exe"]').value.split(',').map((x) => x.trim().toLowerCase()).filter(Boolean)));
  let programs = [];
  try { programs = await invoke('list_programs'); } catch (e) { /* список останется пустым */ }
  const short = (t) => (t.length > 44 ? t.slice(0, 43) + '…' : t);
  fillSelect($('addGame'), [['', t('Добавить игру…')],
    ...programs.filter(([exe]) => !have.has(exe)).map(([exe, title]) => [exe, short(title) + '  ·  ' + exe]),
    ['*', t('Другая: ввести вручную')]], '');
  $('addGame').programs = programs;
}
$('addGame').onchange = () => {
  const exe = $('addGame').value;
  if (!exe) return;
  const found = ($('addGame').programs || []).find(([e]) => e === exe);
  const row = presetRow({ enabled: true, name: found ? found[1].slice(0, 40) : '', exe: found ? [exe] : [],
    source: 'display', monitor: 'follow', fixed_monitor: 0 });
  $('presets').appendChild(row);
  if (!found) row.querySelector('[data-k="name"]').focus();
  fillAddGame();
};
$('btnCancel').onclick = () => $('dlg').close();
$('btnApply').onclick = async () => {
  const list = (s) => s.split(',').map((x) => x.trim()).filter(Boolean);
  const next = { ...cfg };
  for (const k of NUMBERS) next[k] = +field(k).value;
  for (const k of TEXTS) next[k] = field(k).value.trim();
  next.autostart = field('autostart').checked;
  next.lang = field('lang').value;
  next.mute_mic = !field('mic').checked;
  const monRows = [...$('monitors').children];
  if (monRows.length) {
    next.monitors_off = monRows.filter((r) => !r.querySelector('[data-k="on"]').checked).map((r) => r.dataset.id);
    next.main_monitor = (monRows.find((r) => r.querySelector('[data-k="main"]').checked) || monRows[0]).dataset.id;
  }
  next.bitrate_kbps = +field('quality').value;
  next.fps = +field('fps').value;
  next.presets = [...$('presets').children].map((row) => {
    const f = (k) => row.querySelector('[data-k="' + k + '"]');
    return { ...row.preset, enabled: f('enabled').checked, bitrate_kbps: +f('q').value, name: f('name').value.trim() || t('Без названия'), exe: list(f('exe').value) };
  }).filter((p) => p.exe.length);
  try {
    cfg = await invoke('set_config', { cfg: next });
    if (syncLang(cfg.lang)) return;
    showSkipStep();
    $('dlg').close();
    refresh(true);
  } catch (e) { toast('Не удалось сохранить настройки: ' + e, true); }
};

// ---------- запуск ----------
// Ошибки самой страницы попадают в общий журнал, каждая один раз.
const seenErrors = new Set();
const logError = (text) => {
  if (seenErrors.has(text) || seenErrors.size > 20) return;
  seenErrors.add(text);
  invoke('ui_error', { text }).catch(() => {});
};
window.addEventListener('error', (e) => { if (e.message) logError(e.message + ' (' + (e.filename || '').split('/').pop() + ':' + e.lineno + ')'); });
window.addEventListener('unhandledrejection', (e) => logError(String((e.reason && e.reason.stack) || e.reason)));
draw();
(async () => {
  try { cfg = await invoke('get_config'); } catch (e) { /* возьмём значения по умолчанию */ }
  if (cfg && syncLang(cfg.lang)) return;
  showSkipStep();
  await poll();
  await refresh(true);
  // Окно могло быть создано ради повтора: по клавише или сразу после ухода из игры.
  await onReplay();
  await toLatest();
  checkUpdate();
})();
setInterval(poll, 1000);
// Надпись на кнопке обновления не должна устаревать: проверка повторяется раз в час и при показе окна.
setInterval(checkUpdate, 3600000);
document.addEventListener('visibilitychange', () => { if (!document.hidden) checkUpdate(); });
// Окно из трея не всегда сообщает о показе, поэтому проверяем и при переходе в окно, не чаще раза в минуту.
let updAsked = 0;
window.addEventListener('focus', () => { if (Date.now() - updAsked > 60000) { updAsked = Date.now(); checkUpdate(); } });
setInterval(refresh, 5000);
requestAnimationFrame(frame);
