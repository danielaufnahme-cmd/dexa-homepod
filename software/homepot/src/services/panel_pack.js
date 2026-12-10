// ===== Feature pack: extra tabs. Each tab registers a loader in LOADERS. =====
const PACK_TABS = [['meetings', 'Summarized', 'wallpapers'], ['clock', 'Clock & Frame', 'wallpapers'], ['music', 'Music', 'wallpapers'], ['camera', 'Camera', 'wallpapers'], ['voice', 'Voice', 'wallpapers'], ['parcels', 'Deliveries', 'system'], ['travel', 'Travel', 'system'], ['study', 'Study & Flashcards', 'system'], ['backup', 'Backup', 'system'], ['alerts', 'Alerts', 'system'], ['power', 'Power', 'system'], ['radar', 'Radar', 'system'], ['diag', 'Hardware', 'system'], ['health', 'Health', 'system'], ['net', 'Network', 'system'], ['msg', 'Messages & PC', 'system'], ['slides', 'Slides', 'system']];
const tile = (k, v) => el('div', { className: 'tile' }, el('small', { textContent: k }), el('b', { textContent: v }));
const mb = (bytes) => bytes >= 1e9 ? (bytes / 1e9).toFixed(1) + ' GB' : Math.round(bytes / 1e6) + ' MB';
const del = (path) => api(path, { method: 'DELETE' });
async function act(fn, okMsg) {
  try { const r = await fn(); if (okMsg) toast(typeof okMsg === 'function' ? okMsg(r) : okMsg); refresh(); return r; }
  catch (e) { toast(e.message, true); }
}

// ---- preferences (shared by several tabs)
let prefs = {};
async function loadPrefs() {
  prefs = await api('/api/prefs');
  for (const box of document.querySelectorAll('input[id^="pref_"][type=checkbox]')) if (idle(box.id)) box.checked = !!prefs[box.id.slice(5)];
  for (const sel of document.querySelectorAll('select[id^="pref_"]')) if (idle(sel.id)) sel.value = prefs[sel.id.slice(5)];
}
function wirePrefs() {
  for (const box of document.querySelectorAll('input[id^="pref_"][type=checkbox]')) {
    box.addEventListener('change', async () => { if (!await save('/api/prefs', { [box.id.slice(5)]: box.checked })) box.checked = !box.checked; });
  }
  for (const sel of document.querySelectorAll('select[id^="pref_"]')) sel.addEventListener('change', () => save('/api/prefs', { [sel.id.slice(5)]: sel.value }));
}

// ---- Clock & Frame: clock face and photo frame
const FACES = [['modern', 'Modern Bold'], ['analog', 'Minimal Analog']];
$('face_chips').replaceChildren(...FACES.map(([id, name]) => el('button', {
  className: 'chip', textContent: name, type: 'button', onclick: () => act(() => postJson('/api/prefs', { clock_face: id }), 'Clock face: ' + name),
})));
let frameList = '';
async function loadFrame() {
  const f = await api('/api/frame/photos');
  [...$('face_chips').children].forEach((b, i) => b.setAttribute('aria-pressed', FACES[i][0] === prefs.clock_face));
  const key = f.photos.join('|');
  if (key === frameList) return;
  frameList = key;
  $('frame_grid').replaceChildren(...f.photos.map((file) => {
    const q = encodeURIComponent(file);
    return el('div', { className: 'wall' },
      el('img', { src: '/api/frame/photo?thumb=1&file=' + q, alt: '', loading: 'lazy' }),
      el('span', {}, el('button', { className: 'btn quiet', textContent: 'Remove', onclick: () => act(() => del('/api/frame/photos?file=' + q), 'Photo removed') })));
  }));
}
async function uploadFrame(files) {
  let done = 0;
  for (const file of files) {
    if (file.size > 6 * 1024 * 1024) { toast(file.name + ' is larger than 6 MB', true); continue; }
    try { await api('/api/frame/photos', { method: 'POST', body: file }); done++; } catch (e) { toast(file.name + ': ' + e.message, true); }
  }
  if (done) toast(done + ' photo' + (done === 1 ? '' : 's') + ' added');
  refresh();
}
$('frame_file').addEventListener('change', () => { uploadFrame([...$('frame_file').files]); $('frame_file').value = ''; });
for (const ev of ['dragover', 'dragleave', 'drop']) $('frame_drop').addEventListener(ev, (e) => {
  e.preventDefault(); $('frame_drop').classList.toggle('over', ev === 'dragover');
  if (ev === 'drop') uploadFrame([...e.dataTransfer.files]);
});
let alarmKey = '';
async function loadAlarms() {
  const a = await api('/api/alarms');
  const key = JSON.stringify(a.alarms);
  if (key === alarmKey) return;
  alarmKey = key;
  $('alarm_list').replaceChildren(...a.alarms.map((al) => {
    const box = el('input', { type: 'checkbox', checked: al.anti_oversleep, ariaLabel: 'Anti-oversleep for this alarm' });
    box.addEventListener('change', async () => { if (!await save('/api/alarms/oversleep', { id: al.id, on: box.checked })) box.checked = !box.checked; alarmKey = ''; });
    const time = String(al.hour).padStart(2, '0') + ':' + String(al.minute).padStart(2, '0');
    return el('div', { className: 'item' },
      el('span', {}, el('b', { textContent: time }), el('small', { textContent: ' ' + (al.label || 'Alarm') + (al.repeat_daily ? ' · daily' : '') })),
      el('label', {}, box, ' Anti-oversleep'));
  }));
}
LOADERS.clock = async () => { await loadPrefs(); await Promise.all([loadFrame(), loadAlarms()]); };

// ---- Music: offline cache
async function loadCache() {
  const c = await api('/api/music/cache');
  $('cache_tiles').replaceChildren(tile('Saved tracks', String(c.tracks.length)), tile('Space used', mb(c.bytes)), tile('Favorites not saved yet', String(c.favorites_missing)));
  $('cache_favs').disabled = c.job.running || c.favorites_missing === 0;
  $('cache_queue').disabled = $('cache_playlist_go').disabled = c.job.running;
  $('cache_job').hidden = !c.job.running && !c.job.errors.length;
  $('cache_bar').style.width = (c.job.total ? c.job.done / c.job.total * 100 : 0) + '%';
  $('cache_job_text').textContent = c.job.running
    ? 'Saving ' + (c.job.done + 1) + ' of ' + c.job.total + ': ' + c.job.current
    : (c.job.errors.length ? c.job.errors.length + ' could not be saved: ' + c.job.errors[0] : '');
  $('cache_list').replaceChildren(...c.tracks.map((t) => el('div', { className: 'item' },
    el('div', { className: 'main' }, el('b', { textContent: t.title }), el('small', { textContent: t.artist + ' · ' + mb(t.bytes) })),
    el('button', { className: 'btn quiet', textContent: 'Remove', onclick: () => act(() => del('/api/music/cache?id=' + encodeURIComponent(t.id)), 'Removed') }))));
  if (!c.tracks.length) $('cache_list').replaceChildren(el('div', { className: 'empty', textContent: 'Nothing saved yet.' }));
}
const cacheMsg = (r) => r.queued ? 'Saving ' + r.queued + ' track' + (r.queued === 1 ? '' : 's') : 'Already saved';
$('cache_favs').addEventListener('click', () => act(() => postJson('/api/music/cache', { what: 'favorites' }), cacheMsg));
$('cache_queue').addEventListener('click', () => act(() => postJson('/api/music/cache', { what: 'queue' }), cacheMsg));
$('cache_playlist_go').addEventListener('click', () => {
  const url = $('cache_playlist').value.trim();
  if (url) act(() => postJson('/api/music/cache', { what: 'playlist', playlist: url }), cacheMsg);
});

// ---- Music: sleep sounds
const SLEEP = [['rain', 'Rain'], ['brown_noise', 'Brown noise'], ['white_noise', 'White noise'], ['ocean', 'Ocean waves'], ['forest', 'Forest'], ['', 'Stop']];
$('sleep_chips').replaceChildren(...SLEEP.map(([kind, name]) => el('button', {
  className: 'chip', textContent: name, type: 'button',
  onclick: () => act(() => postJson('/api/sleep-sound', { kind, minutes: +$('sleep_minutes').value }), (r) => r.message),
})));
async function loadSleep() {
  const s = await api('/api/sleep-sound');
  [...$('sleep_chips').children].forEach((b, i) => b.setAttribute('aria-pressed', SLEEP[i][0] !== '' && SLEEP[i][0] === s.current));
}
LOADERS.music = async () => { await Promise.all([loadCache(), loadSleep()]); if (window.loadDj) await loadDj(); };

// ---- Power: tiles + two 24 h line charts
function drawChart(id, points, key, unit, max) {
  const c = $(id), dpr = window.devicePixelRatio || 1, w = c.clientWidth, h = c.clientHeight;
  if (!w) return;
  c.width = w * dpr; c.height = h * dpr;
  const g = c.getContext('2d'); g.scale(dpr, dpr);
  const css = getComputedStyle(document.documentElement);
  const ink = css.getPropertyValue('--ink').trim(), faint = css.getPropertyValue('--faint').trim(), line = css.getPropertyValue('--line-strong').trim();
  const L = 34, R = 6, T = 18, B = 20, pw = w - L - R, ph = h - T - B;
  const now = Date.now() / 1000, t0 = now - 86400;
  const top = max || Math.max(1, Math.ceil(Math.max(...points.map((p) => p[key]), 0) * 1.15));
  g.font = '11px system-ui, sans-serif'; g.fillStyle = faint; g.strokeStyle = line; g.lineWidth = 1;
  for (let i = 0; i <= 2; i++) {            // horizontal grid + value labels
    const y = T + ph - ph * i / 2;
    g.beginPath(); g.moveTo(L, y + .5); g.lineTo(w - R, y + .5); g.stroke();
    g.textAlign = 'right'; g.fillText((top * i / 2).toFixed(top < 10 ? 1 : 0), L - 6, y + 4);
  }
  g.textAlign = 'center';
  for (const hrs of [24, 18, 12, 6, 0]) g.fillText(hrs ? '-' + hrs + ' h' : 'now', Math.min(w - R - 10, Math.max(L + 14, L + pw * (1 - hrs / 24))), h - 5);
  if (!points.length) { g.textAlign = 'center'; g.fillText('No samples yet', L + pw / 2, T + ph / 2); return; }
  g.strokeStyle = ink; g.lineWidth = 1.75; g.lineJoin = 'round'; g.beginPath();
  let prev = null;
  for (const p of points) {
    const x = L + pw * (p.t - t0) / 86400, y = T + ph - ph * Math.min(1, p[key] / top);
    // A gap of more than 5 minutes (device was off) breaks the line instead of bridging it.
    if (prev === null || p.t - prev > 300) g.moveTo(x, y); else g.lineTo(x, y);
    prev = p.t;
  }
  g.stroke();
  const last = points[points.length - 1];
  g.fillStyle = ink; g.textAlign = 'right';
  g.fillText("now " + last[key].toFixed(1) + " " + unit, w - R, 11);
}
$('travel_on').addEventListener('change', async () => {
  const on = $('travel_on').checked;
  if (!await save('/api/guards', { travel_mode: on }, on ? 'Travel mode on' : 'Travel mode off')) $('travel_on').checked = !on;
});
LOADERS.power = async () => {
  const g = await api('/api/guards');
  if (idle('travel_on')) $('travel_on').checked = !!g.travel_mode;
  const p = await api('/api/power');
  $('power_none').hidden = p.now.available; $('power_live').hidden = !p.now.available;
  if (!p.now.available) return;
  const n = p.now;
  $('power_tiles').replaceChildren(
    tile('Battery', Math.round(n.percent) + '%'), tile('Power draw', n.watts.toFixed(1) + ' W'),
    tile(n.charging ? 'Status' : 'Time left', n.charging ? 'Charging' : (p.runtime || '–')),
    tile('Voltage', n.voltage.toFixed(2) + ' V'), tile('Current', Math.abs(n.current_a).toFixed(2) + ' A'), tile('Charge cycles', String(n.cycles)));
  drawChart('chart_w', p.history, 'w', 'W');
  drawChart('chart_pct', p.history, 'pct', '%', 100);
};
wirePrefs();

// ---- Camera: mirror, scans, presence
let camKey = '';
$('mirror_on').addEventListener('change', () => save('/api/camera/mirror', { on: $('mirror_on').checked }));
$('stream_btn').addEventListener('click', () => {
  const img = $('cam_stream'), on = img.hidden;
  img.hidden = !on;
  img.src = on ? '/api/camera/stream?t=' + Date.now() : '';
  $('stream_btn').textContent = on ? 'Hide live picture' : 'Show live picture here';
});
$('cam_stream').addEventListener('error', () => {
  if ($('cam_stream').hidden) return;
  $('cam_stream').hidden = true; $('cam_none').hidden = false; $('stream_btn').textContent = 'Show live picture here';
});
$('scan_btn').addEventListener('click', async () => {
  $('scan_btn').disabled = true; toast('Scanning…');
  await act(() => postJson('/api/scans', { telegram: $('scan_tg').checked }), (r) => 'Scan saved: ' + r.title);
  $('scan_btn').disabled = false;
});
const saveFirstSight = () => save('/api/briefing/first-sight', { enabled: $('fs_enabled').checked, window_start: $('fs_start').value, window_end: $('fs_end').value });
for (const id of ['fs_enabled', 'fs_start', 'fs_end']) $(id).addEventListener('change', saveFirstSight);
LOADERS.camera = async () => {
  await loadPrefs();
  const c = await api('/api/camera/state');
  if (idle('mirror_on')) $('mirror_on').checked = c.mirror;
  $('cam_none').hidden = c.camera || !$('cam_stream').hidden;
  $('sit_min').textContent = c.sitting_min ? 'At the desk for ' + c.sitting_min + ' min.' : '';
  if (idle('fs_enabled')) $('fs_enabled').checked = c.first_sight.enabled;
  if (idle('fs_start')) $('fs_start').value = c.first_sight.window_start;
  if (idle('fs_end')) $('fs_end').value = c.first_sight.window_end;
  const key = JSON.stringify(c.scans.map((s) => s.id));
  if (key === camKey) return;
  camKey = key;
  $('scan_list').replaceChildren(...c.scans.map((s) => el('div', { className: 'item' },
    el('span', {}, el('b', { textContent: s.title }), el('small', { textContent: ' ' + s.created + (s.total ? ' · ' + s.total + ' ' + s.currency : '') }),
      el('div', { textContent: s.summary })),
    el('span', { className: 'actions' },
      el('a', { className: 'btn quiet', textContent: 'Picture', href: '/api/scans/file?file=' + s.id + '.jpg', target: '_blank' }),
      el('a', { className: 'btn quiet', textContent: 'Text', href: '/api/scans/file?file=' + s.id + '.md', target: '_blank' }),
      el('button', { className: 'btn quiet', textContent: 'Telegram', type: 'button', onclick: () => act(() => api('/api/scans/telegram?id=' + s.id, { method: 'POST' }), 'Sent to Telegram') }),
      el('button', { className: 'btn quiet', textContent: 'Remove', type: 'button', onclick: () => act(() => del('/api/scans?id=' + s.id), 'Scan removed') })))));
};

// ---- Voice: intercom, tutor, notes, routines
$('ic_send').addEventListener('click', async () => {
  if (await act(() => postJson('/api/intercom', { text: $('ic_text').value }), 'Speaking on the Dexa HomePod')) $('ic_text').value = '';
});
// Recorded in the browser, sent as a 16 kHz mono WAV (the one format every device can play).
function wavOf(samples, rate) {
  const v = new DataView(new ArrayBuffer(44 + samples.length * 2));
  const str = (o, t) => [...t].forEach((c, i) => v.setUint8(o + i, c.charCodeAt(0)));
  str(0, 'RIFF'); v.setUint32(4, 36 + samples.length * 2, true); str(8, 'WAVEfmt '); v.setUint32(16, 16, true);
  v.setUint16(20, 1, true); v.setUint16(22, 1, true); v.setUint32(24, rate, true); v.setUint32(28, rate * 2, true);
  v.setUint16(32, 2, true); v.setUint16(34, 16, true); str(36, 'data'); v.setUint32(40, samples.length * 2, true);
  samples.forEach((x, i) => v.setInt16(44 + i * 2, Math.max(-1, Math.min(1, x)) * 32767, true));
  return new Blob([v], { type: 'audio/wav' });
}
let rec = null;
async function recStart() {
  if (rec) return;
  if (!navigator.mediaDevices || !window.MediaRecorder) return toast('This browser cannot record here. Recording needs HTTPS or localhost.', true);
  try {
    const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
    const chunks = [];
    rec = new MediaRecorder(stream);
    rec.ondataavailable = (e) => chunks.push(e.data);
    rec.onstop = async () => {
      stream.getTracks().forEach((t) => t.stop());
      $('ic_state').textContent = 'Sending…';
      try {
        const ctx = new (window.AudioContext || window.webkitAudioContext)();
        const audio = await ctx.decodeAudioData(await new Blob(chunks).arrayBuffer());
        const off = new OfflineAudioContext(1, Math.ceil(audio.duration * 16000), 16000);
        const src = off.createBufferSource(); src.buffer = audio; src.connect(off.destination); src.start();
        const mono = (await off.startRendering()).getChannelData(0);
        await api('/api/intercom', { method: 'POST', body: wavOf(mono, 16000) });
        toast('Playing on the Dexa HomePod');
      } catch (e) { toast(e.message, true); }
      $('ic_state').textContent = ''; rec = null;
    };
    rec.start(); $('ic_state').textContent = 'Recording… release to send';
  } catch (e) { toast('No microphone: ' + e.message, true); }
}
const recStop = () => { if (rec && rec.state === 'recording') rec.stop(); };
$('ic_rec').addEventListener('pointerdown', recStart);
for (const ev of ['pointerup', 'pointerleave', 'pointercancel']) $('ic_rec').addEventListener(ev, recStop);

const dictate = (action, msg) => act(() => postJson('/api/notes/dictation', { action }), msg);
$('note_start').addEventListener('click', () => dictate('start', 'Listening on the Dexa HomePod'));
$('note_save').addEventListener('click', () => dictate('save', 'Note saved'));
$('note_cancel').addEventListener('click', () => dictate('cancel', 'Discarded'));
let noteFile = '', noteKey = '';
async function openNote(file) {
  const r = await fetch('/api/notes/file?file=' + encodeURIComponent(file));
  if (!r.ok) return toast('The note is gone', true);
  noteFile = file; $('note_text').value = await r.text(); $('note_editor').hidden = false; $('note_text').focus();
}
$('note_close').addEventListener('click', () => { $('note_editor').hidden = true; noteFile = ''; });
$('note_write').addEventListener('click', () => act(async () => {
  await api('/api/notes/file?file=' + encodeURIComponent(noteFile), { method: 'PUT', body: $('note_text').value });
  noteKey = '';
}, 'Note saved'));

// Routine Builder
const SOUNDS = ['rain', 'ocean', 'forest', 'white_noise', 'brown_noise'];
const RT_NEW = {
  night_mode: () => ({ do: 'night_mode', on: true }), brightness: () => ({ do: 'brightness', percent: 30 }),
  volume: () => ({ do: 'volume', percent: 30 }), sleep_sound: () => ({ do: 'sleep_sound', kind: 'rain', minutes: 30 }),
  playlist: () => ({ do: 'playlist', query: '' }), alarm: () => ({ do: 'alarm', time: '07:00' }), say: () => ({ do: 'say', text: '' }),
};
const RT_LABEL = { night_mode: 'Night Mode', brightness: 'Brightness %', volume: 'Volume %', sleep_sound: 'Sleep sound', playlist: 'Playlist', alarm: 'Alarm at', say: 'Say' };
let rtActions = [], rtKey = '';
function field(a, key, props) {
  const input = el('input', Object.assign({ value: a[key], oninput: () => { a[key] = props.type === 'number' ? +input.value : input.value; } }, props));
  return input;
}
function actionEditor(a) {
  if (a.do === 'night_mode') {
    const s = el('select', { onchange: () => { a.on = s.value === 'on'; } }, el('option', { value: 'on', textContent: 'On' }), el('option', { value: 'off', textContent: 'Off' }));
    s.value = a.on ? 'on' : 'off'; return [s];
  }
  if (a.do === 'brightness' || a.do === 'volume') return [field(a, 'percent', { type: 'number', min: a.do === 'volume' ? 0 : 5, max: 100 })];
  if (a.do === 'sleep_sound') {
    const s = el('select', { onchange: () => { a.kind = s.value; } }, el('option', { value: '', textContent: 'Stop' }), ...SOUNDS.map((k) => el('option', { value: k, textContent: k.replace('_', ' ') })));
    s.value = a.kind; return [s, field(a, 'minutes', { type: 'number', min: 0, max: 600, title: 'Minutes (0 = until stopped)' })];
  }
  if (a.do === 'alarm') return [field(a, 'time', { type: 'time' })];
  return [field(a, a.do === 'playlist' ? 'query' : 'text', { type: 'text', placeholder: a.do === 'playlist' ? 'Playlist, artist or song' : 'What to say' })];
}
function drawActions() {
  $('rt_actions').replaceChildren(...rtActions.map((a, i) => el('div', { className: 'item' },
    el('span', {}, el('b', { textContent: (i + 1) + '. ' + RT_LABEL[a.do] + ' ' }), ...actionEditor(a)),
    el('span', { className: 'actions' },
      el('button', { className: 'btn quiet', textContent: 'Up', type: 'button', disabled: i === 0, onclick: () => { rtActions.splice(i - 1, 0, rtActions.splice(i, 1)[0]); drawActions(); } }),
      el('button', { className: 'btn quiet', textContent: 'Remove', type: 'button', onclick: () => { rtActions.splice(i, 1); drawActions(); } })))));
}
$('rt_add').addEventListener('click', () => { rtActions.push(RT_NEW[$('rt_kind').value]()); drawActions(); });
$('rt_save').addEventListener('click', async () => {
  const body = { name: $('rt_name').value, phrases: $('rt_phrases').value.split('\n').map((p) => p.trim()).filter(Boolean), actions: rtActions };
  if (await act(() => postJson('/api/routines', body), 'Routine saved')) { $('rt_name').value = ''; $('rt_phrases').value = ''; rtActions = []; drawActions(); }
});
function editRoutine(r) {
  $('rt_name').value = r.name; $('rt_phrases').value = r.phrases.join('\n'); rtActions = JSON.parse(JSON.stringify(r.actions)); drawActions(); $('rt_name').focus();
}
LOADERS.voice = async () => {
  const [t, n, r] = await Promise.all([api('/api/tutor'), api('/api/notes'), api('/api/routines')]);
  $('tutor_chips').replaceChildren(
    ...t.languages.map((lang) => el('button', { className: 'chip', type: 'button', textContent: lang, ariaPressed: String(t.on && t.lang === lang),
      onclick: () => act(() => postJson('/api/tutor', { on: true, lang }), 'Tutor: ' + lang) })),
    el('button', { className: 'chip', type: 'button', textContent: 'Off', ariaPressed: String(!t.on), onclick: () => act(() => postJson('/api/tutor', { on: false }), 'Tutor off') }));
  $('tutor_state').textContent = 'Streak: ' + t.streak_days + ' day' + (t.streak_days === 1 ? '' : 's') + ' · today ' + t.today_min + ' of 5 minutes';
  $('note_start').disabled = n.dictating; $('note_save').disabled = $('note_cancel').disabled = !n.dictating;
  $('note_draft').textContent = n.dictating ? 'Dictating: ' + (n.draft || '…') : '';
  const nk = JSON.stringify(n.notes);
  if (nk !== noteKey) {
    noteKey = nk;
    $('note_list').replaceChildren(...n.notes.map((note) => {
      const q = encodeURIComponent(note.file);
      return el('div', { className: 'item' },
        el('span', {}, el('b', { textContent: note.title }), el('small', { textContent: ' ' + note.file.slice(5, 13) })),
        el('span', { className: 'actions' },
          el('button', { className: 'btn quiet', textContent: 'Open', type: 'button', onclick: () => openNote(note.file) }),
          el('button', { className: 'btn quiet', textContent: 'Telegram', type: 'button', onclick: () => act(() => api('/api/notes/telegram?file=' + q, { method: 'POST' }), 'Sent to Telegram') }),
          el('button', { className: 'btn quiet', textContent: 'Remove', type: 'button', onclick: () => act(() => del('/api/notes?file=' + q), 'Note removed') })));
    }));
  }
  const rk = JSON.stringify(r.routines);
  if (rk !== rtKey) {
    rtKey = rk;
    $('rt_list').replaceChildren(...r.routines.map((rt) => {
      const q = encodeURIComponent(rt.name);
      return el('div', { className: 'item' },
        el('span', {}, el('b', { textContent: rt.name }), el('small', { textContent: ' "' + rt.phrases.join('", "') + '" · ' + rt.actions.map((a) => RT_LABEL[a.do].replace(' %', '').replace(' at', '')).join(' → ') })),
        el('span', { className: 'actions' },
          el('button', { className: 'btn quiet', textContent: 'Run', type: 'button', onclick: () => act(() => api('/api/routines/run?name=' + q, { method: 'POST' }), 'Routine started') }),
          el('button', { className: 'btn quiet', textContent: 'Edit', type: 'button', onclick: () => editRoutine(rt) }),
          el('button', { className: 'btn quiet', textContent: 'Remove', type: 'button', onclick: () => act(() => del('/api/routines?name=' + q), 'Routine removed') })));
    }));
  }
};

// ---- Alerts: Away Mode log
let alertKey = '';
$('alerts_clear').addEventListener('click', () => act(() => del('/api/alerts'), 'Log cleared'));
LOADERS.alerts = async () => {
  const a = await api('/api/alerts');
  $('away_state').textContent = a.away_mode ? 'Away Mode is on.' : 'Away Mode is off.';
  $('alerts_none').hidden = a.alerts.length > 0;
  const key = JSON.stringify(a.alerts);
  if (key === alertKey) return;
  alertKey = key;
  $('alert_list').replaceChildren(...a.alerts.map((x) => el('div', { className: 'item' },
    el('span', {}, el('b', { textContent: x.label }), el('small', { textContent: ' ' + x.time + ' · ' + Math.round(x.confidence * 100) + '% sure' + (x.telegram ? ' · sent to Telegram' : '') })),
    x.photo ? el('a', { href: '/api/alerts/photo?file=' + x.photo, target: '_blank' }, el('img', { src: '/api/alerts/photo?file=' + x.photo, alt: 'Camera picture', loading: 'lazy', style: 'height:64px;border-radius:8px' })) : el('small', { textContent: 'No picture' }))));
};

// ---- Remote DJ (in the Music tab)
const mmss = (s) => Math.floor(s / 60) + ':' + String(Math.floor(s % 60)).padStart(2, '0');
const djCtl = (action, value) => act(() => postJson('/api/music/control', { action, value }));
$('dj_prev').addEventListener('click', () => djCtl('prev'));
$('dj_next').addEventListener('click', () => djCtl('next'));
$('dj_toggle').addEventListener('click', () => djCtl('toggle'));
$('dj_vol').addEventListener('change', () => djCtl('volume', $('dj_vol').value / 100));
$('dj_seek').addEventListener('change', () => act(() => postJson('/api/music/seek', { position_s: +$('dj_seek').value })));
async function djSearch() {
  const query = $('dj_query').value.trim();
  if (!query) return;
  $('dj_search').disabled = true;
  try {
    const r = await postJson('/api/music/search', { query });
    $('dj_results').replaceChildren(...r.tracks.map((track) => el('div', { className: 'item' },
      el('span', {}, el('b', { textContent: track.title }), el('small', { textContent: ' ' + track.artist + (track.duration_s ? ' · ' + mmss(track.duration_s) : '') })),
      el('span', { className: 'actions' },
        el('button', { className: 'btn', textContent: 'Play', type: 'button', onclick: () => act(() => postJson('/api/music/play', { track }), 'Playing ' + track.title) }),
        el('button', { className: 'btn quiet', textContent: 'Next', type: 'button', onclick: () => act(() => postJson('/api/music/queue', { track, next: true }), 'Plays next') }),
        el('button', { className: 'btn quiet', textContent: 'Queue', type: 'button', onclick: () => act(() => postJson('/api/music/queue', { track }), 'Added to the queue') })))));
    if (!r.tracks.length) toast('Nothing found');
  } catch (e) { toast(e.message, true); }
  $('dj_search').disabled = false;
}
$('dj_search').addEventListener('click', djSearch);
$('dj_query').addEventListener('keydown', (e) => { if (e.key === 'Enter') djSearch(); });
let djKey = '', djDrag = -1;
window.loadDj = async () => {
  const m = await api('/api/music/state');
  const t = m.current;
  $('dj_now').replaceChildren(t ? el('p', {}, el('b', { textContent: t.title }), ' ', el('small', { textContent: t.artist + ' · ' + mmss(m.position_s) + ' / ' + mmss(t.duration_s) })) : el('p', { textContent: 'Nothing is playing.' }));
  $('dj_toggle').textContent = m.playing ? 'Pause' : 'Play';
  if (idle('dj_seek')) { $('dj_seek').max = t ? Math.max(1, Math.floor(t.duration_s)) : 1; $('dj_seek').value = Math.floor(m.position_s); }
  if (idle('dj_vol')) $('dj_vol').value = Math.round(m.volume * 100);
  $('dj_empty').hidden = m.queue.length > 0;
  const key = JSON.stringify([m.queue.map((q) => q.id), m.queue_pos]);
  if (key === djKey) return;
  djKey = key;
  const move = (from, to) => act(() => postJson('/api/music/queue/reorder', { from, to }));
  $('dj_queue').replaceChildren(...m.queue.map((q, i) => {
    const row = el('div', { className: 'item', draggable: true },
      el('span', {}, el('b', { textContent: (i === m.queue_pos ? '▶ ' : '') + q.title }), el('small', { textContent: ' ' + q.artist })),
      el('span', { className: 'actions' },
        el('button', { className: 'btn quiet', textContent: 'Up', type: 'button', disabled: i === 0, onclick: () => move(i, i - 1) }),
        el('button', { className: 'btn quiet', textContent: 'Down', type: 'button', disabled: i === m.queue.length - 1, onclick: () => move(i, i + 1) }),
        el('button', { className: 'btn quiet', textContent: 'Play', type: 'button', onclick: () => act(() => postJson('/api/music/play', { index: i })) }),
        el('button', { className: 'btn quiet', textContent: 'Remove', type: 'button', onclick: () => act(() => del('/api/music/queue?index=' + i)) })));
    // Drag a row onto another to move it there.
    row.addEventListener('dragstart', () => { djDrag = i; });
    row.addEventListener('dragover', (e) => e.preventDefault());
    row.addEventListener('drop', (e) => { e.preventDefault(); if (djDrag >= 0 && djDrag !== i) move(djDrag, i); djDrag = -1; });
    return row;
  }));
};

// ---- Hardware: diagnostics and LED colours
const diagSay = (text) => { $('diag_result').textContent = text; };
$('diag_sweep').addEventListener('click', () => act(() => api('/api/diag/speaker-sweep', { method: 'POST' }), 'Playing a 3 second sweep'));
$('diag_led').addEventListener('click', () => act(() => api('/api/diag/led-test', { method: 'POST' }), 'LEDs: red, green, blue, white'));
$('diag_cam').addEventListener('click', async () => {
  const r = await act(() => api('/api/diag/camera-test', { method: 'POST' }));
  if (r) diagSay('Camera frame: ' + r.width + ' x ' + r.height + ', ' + Math.round(r.bytes / 1024) + ' kB in ' + r.ms + ' ms');
});
let touchOn = false;
$('diag_touch').addEventListener('click', () => act(() => postJson('/api/diag/touch-test', { on: !touchOn }), touchOn ? 'Touch test ended' : 'Tap the targets on the Dexa HomePod'));
const LED_KEYS = ['listening', 'thinking', 'speaking', 'music'];
for (const k of LED_KEYS) $('led_' + k).addEventListener('change', () => save('/api/leds', { [k]: $('led_' + k).value }));
$('led_music_glow').addEventListener('change', () => save('/api/leds', { music_glow: $('led_music_glow').checked }));
const num = (v, digits, unit) => v == null ? 'n/a' : v.toFixed(digits) + unit;
LOADERS.diag = async () => {
  const [d, l] = await Promise.all([api('/api/diag/status'), api('/api/leds')]);
  const th = d.cpu.throttle;
  $('diag_tiles').replaceChildren(
    tile('Microphone', num(d.mic_db, 0, ' dB')),
    tile('Camera', d.camera.running ? num(d.camera.fps, 1, ' fps') : 'off'),
    tile('Battery', d.power.available ? num(d.power.voltage, 2, ' V') + ' · ' + num(d.power.current_a, 2, ' A') : 'no sensor'),
    tile('CPU', num(d.cpu.temp_c, 1, ' °C')),
    tile('Load', num(d.cpu.load_1m, 2, '')),
    tile('Throttling', !th ? 'n/a' : th.under_voltage ? 'Under-voltage' : th.throttled ? 'Throttled' : th.happened_since_boot ? 'Earlier (' + th.raw + ')' : 'None'),
    tile('LEDs', l.available ? d.leds.mode : 'not found'));
  // -60 dB .. 0 dB across the bar.
  $('diag_mic').style.width = (d.mic_db == null ? 0 : Math.max(0, Math.min(100, (d.mic_db + 60) / 0.6))) + '%';
  $('diag_buttons').replaceChildren(
    ...d.buttons.gpio.map((b) => el('div', { className: 'item' }, el('span', {}, el('b', { textContent: b.name }), el('small', { textContent: ' GPIO ' + b.pin })),
      el('span', { textContent: b.level == null ? 'not available' : (b.level === (d.buttons.active_low ? 0 : 1) ? 'pressed' : 'released') }))),
    ...d.buttons.presses.map((p) => el('div', { className: 'item' }, el('span', { textContent: p.time + ' ' + p.button }), el('small', { textContent: p.press }))));
  touchOn = d.touch.active;
  $('diag_touch').textContent = touchOn ? 'End touch test' : 'Touch test';
  if (touchOn || d.touch.taps.length) $('diag_touch_state').textContent = d.touch.taps.length + ' taps: ' + d.touch.taps.map((t) => Math.round(t[0]) + ',' + Math.round(t[1])).join('  ');
  for (const k of LED_KEYS) if (idle('led_' + k)) $('led_' + k).value = l.colors[k];
  if (idle('led_music_glow')) $('led_music_glow').checked = l.colors.music_glow;
};

// ---- Summarized: meeting recorder
const clockOf = (s) => (s >= 3600 ? Math.floor(s / 3600) + ':' + String(Math.floor(s / 60) % 60).padStart(2, '0') : Math.floor(s / 60)) + ':' + String(s % 60).padStart(2, '0');
let mtOpen = null, mtKey = '', mtRecording = false, mtTimer = 0;
$('mt_toggle').addEventListener('click', () => act(() => api('/api/meetings/toggle', { method: 'POST' }), (r) => r.recording ? 'Recording' : 'Stopped. The summary is on its way'));
$('mt_delete_audio').addEventListener('change', async () => {
  if (!await save('/api/meetings/settings', { delete_audio_after_summary: $('mt_delete_audio').checked })) $('mt_delete_audio').checked = !$('mt_delete_audio').checked;
});
$('mt_search').addEventListener('input', () => { clearTimeout(mtTimer); mtTimer = setTimeout(() => { mtKey = ''; refresh(); }, 250); });
function mtSection(title, items) {
  return el('div', {}, el('h3', { textContent: title }), items.length ? el('ul', {}, ...items.map((t) => el('li', { textContent: t }))) : el('p', { textContent: 'None.' }));
}
async function openMeeting(id) {
  let d;
  try { d = await api('/api/meetings/detail?id=' + encodeURIComponent(id)); } catch (e) { return toast(e.message, true); }
  mtOpen = d;
  $('mt_title').textContent = d.summary.title;
  $('mt_meta').textContent = d.date + ' · ' + clockOf(d.duration_s) + (d.participants.length ? ' · ' + d.participants.join(', ') : '');
  $('mt_body').replaceChildren(mtSection('Key points', d.summary.key_points), mtSection('Decisions', d.summary.decisions), mtSection('Action items', d.summary.action_items));
  $('mt_transcript').textContent = d.transcript || 'No speech was transcribed.';
  const speakers = [...new Set(d.transcript.split('\n').map((l) => l.split(': ')[0]).filter((n) => n && n.length <= 40))];
  $('mt_from').replaceChildren(...speakers.map((n) => el('option', { value: n, textContent: n })));
  $('mt_detail').hidden = false;
  $('mt_detail').scrollIntoView({ behavior: 'smooth', block: 'nearest' });
}
$('mt_close').addEventListener('click', () => { $('mt_detail').hidden = true; mtOpen = null; });
$('mt_show_tr').addEventListener('click', () => {
  $('mt_transcript').hidden = !$('mt_transcript').hidden;
  $('mt_show_tr').textContent = $('mt_transcript').hidden ? 'Show transcript' : 'Hide transcript';
});
$('mt_copy').addEventListener('click', async () => {
  if (!mtOpen) return;
  try { await navigator.clipboard.writeText(mtOpen.markdown); toast('Markdown copied'); }
  catch (e) {
    // Plain http on a phone has no clipboard API: select the text instead.
    const t = el('textarea', { value: mtOpen.markdown }); document.body.append(t); t.select();
    const done = document.execCommand('copy'); t.remove(); toast(done ? 'Markdown copied' : 'Copy is not allowed here', !done);
  }
});
$('mt_rename').addEventListener('click', async () => {
  if (!mtOpen) return;
  const id = mtOpen.id;
  if (await act(() => postJson('/api/meetings/rename-speaker', { id, from: $('mt_from').value, to: $('mt_to').value }), 'Speaker renamed')) { $('mt_to').value = ''; mtKey = ''; openMeeting(id); }
});
$('mt_delete').addEventListener('click', async () => {
  if (!mtOpen) return;
  if ($('mt_delete').dataset.sure !== mtOpen.id) { $('mt_delete').dataset.sure = mtOpen.id; $('mt_delete').textContent = 'Tap again to delete'; return; }
  if (await act(() => del('/api/meetings?id=' + encodeURIComponent(mtOpen.id)), 'Meeting deleted')) { $('mt_detail').hidden = true; mtOpen = null; }
  $('mt_delete').dataset.sure = ''; $('mt_delete').textContent = 'Delete';
});
LOADERS.meetings = async () => {
  const m = await api('/api/meetings?q=' + encodeURIComponent($('mt_search').value.trim()));
  mtRecording = m.recording;
  $('mt_toggle').textContent = m.recording ? 'Stop and summarize' : 'Start recording';
  $('mt_state').textContent = m.recording ? '● REC ' + clockOf(m.elapsed_s) : m.summarizing ? 'Summarizing…' : m.waiting_chunks ? m.waiting_chunks + ' part(s) wait for the internet' : '';
  if (idle('mt_delete_audio')) $('mt_delete_audio').checked = m.settings.delete_audio_after_summary;
  $('mt_none').hidden = m.meetings.length > 0;
  $('mt_none').textContent = $('mt_search').value.trim() ? 'Nothing found.' : 'No summaries yet.';
  const key = JSON.stringify(m.meetings);
  if (key === mtKey) return;
  mtKey = key;
  $('mt_list').replaceChildren(...m.meetings.map((x) => el('div', { className: 'item' },
    el('span', {}, el('b', { textContent: x.title }), el('small', { textContent: ' ' + x.date + ' · ' + clockOf(x.duration_s) })),
    el('span', { className: 'actions' }, el('button', { className: 'btn', textContent: 'Open', type: 'button', onclick: () => openMeeting(x.id) })))));
};

// ---- small helpers for the tabs below
const tapTwice = (btn, label, run) => btn.addEventListener('click', () => {
  if (btn.dataset.sure !== '1') { btn.dataset.sure = '1'; btn.textContent = 'Tap again to ' + label.toLowerCase(); setTimeout(() => { btn.dataset.sure = ''; btn.textContent = label; }, 4000); return; }
  btn.dataset.sure = ''; btn.textContent = label; run();
});
const fieldIn = (value, ph, label, props = {}) => el('input', Object.assign({ type: 'text', value: value || '', placeholder: ph, ariaLabel: label, maxLength: 60 }, props));
const clock = (iso) => { const d = new Date(iso); return isNaN(d) ? '' : d.toLocaleString([], { weekday: 'short', day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' }); };

// ---- Face ID reminders (Voice tab)
let remKey = '';
const voiceLoader = LOADERS.voice;
LOADERS.voice = async () => {
  await voiceLoader();
  const r = await api('/api/reminders');
  $('rem_none').hidden = r.reminders.length > 0;
  const key = JSON.stringify(r.reminders);
  if (key === remKey) return;
  remKey = key;
  $('rem_list').replaceChildren(...r.reminders.map((x) => el('div', { className: 'item' },
    el('span', {}, el('b', { textContent: x.text }), el('small', { textContent: ' ' + x.trigger })),
    el('span', { className: 'actions' }, el('button', { className: 'btn quiet', type: 'button', textContent: 'Cancel',
      onclick: () => act(() => del('/api/reminders?id=' + x.id), 'Reminder cancelled') })))));
};

// ---- Deliveries
const PK_STATUS = [['ordered', 'Ordered'], ['shipped', 'Shipped'], ['in_transit', 'In Transit'], ['out_for_delivery', 'Out for Delivery Today'], ['delivered', 'Delivered'], ['exception', 'Delivery Problem'], ['unknown', 'Tracking']];
const pkSnake = (t) => (PK_STATUS.find(([, name]) => name === t) || ['unknown'])[0];
let pkKey = '';
$('pk_add').addEventListener('click', async () => {
  const body = { tracking: $('pk_tracking').value, carrier: $('pk_carrier').value, label: $('pk_label').value };
  if (await act(() => postJson('/api/packages', body), 'Parcel added')) { for (const id of ['pk_tracking', 'pk_carrier', 'pk_label']) $(id).value = ''; pkKey = ''; }
});
LOADERS.parcels = async () => {
  const d = await api('/api/packages');
  $('pk_headline').textContent = d.headline;
  $('pk_none').hidden = d.packages.length > 0;
  const key = JSON.stringify(d);
  if (key === pkKey) return;
  pkKey = key;
  $('pk_list').replaceChildren(...d.packages.map((p) => {
    const sel = el('select', { ariaLabel: 'Status of ' + p.label }, ...PK_STATUS.map(([v, name]) => el('option', { value: v, textContent: name })));
    sel.value = pkSnake(p.status_text);
    sel.addEventListener('change', () => act(() => postJson('/api/packages', { id: p.id, status: sel.value }), 'Status changed'));
    const rm = el('button', { className: 'btn quiet', type: 'button', textContent: 'Remove' });
    tapTwice(rm, 'Remove', () => act(() => del('/api/packages?id=' + p.id), 'Parcel removed'));
    const kids = [el('span', {}, el('b', { textContent: p.label }), el('small', { textContent: ' ' + p.carrier + ' · ' + p.tracking }),
      el('br'), el('small', { textContent: p.status_text + (p.note ? ' · ' + p.note : '') }))];
    const acts = el('span', { className: 'actions' });
    if (typeof p.track_url === 'string' && p.track_url.startsWith('https://')) {
      acts.append(el('a', { className: 'btn', href: p.track_url, target: '_blank', rel: 'noopener noreferrer', textContent: 'Track' }));
    }
    acts.append(sel, rm);
    return el('div', { className: 'item' }, ...kids, acts);
  }));
};

// ---- Travel board
const TS_NUM = ['flight_buffer_min', 'train_buffer_min', 'trip_buffer_min', 'travel_min', 'rush_hour_extra_pct', 'heads_up_min'];
let trKey = '';
$('tr_add').addEventListener('click', async () => {
  const body = { kind: $('tr_kind').value, code: $('tr_code').value, destination: $('tr_dest').value, origin: $('tr_origin').value, depart: $('tr_depart').value };
  if (await act(() => postJson('/api/travel', body), 'Trip added')) { for (const id of ['tr_code', 'tr_dest', 'tr_origin', 'tr_depart']) $(id).value = ''; trKey = ''; }
});
$('ts_save').addEventListener('click', () => {
  const settings = { speak: $('ts_speak').checked };
  for (const k of TS_NUM) settings[k] = Math.max(0, parseInt($('ts_' + k).value, 10) || 0);
  act(() => postJson('/api/travel', { settings }), 'Travel settings saved');
});
LOADERS.travel = async () => {
  const d = await api('/api/travel');
  for (const k of TS_NUM) if (idle('ts_' + k)) $('ts_' + k).value = d.settings[k];
  if (idle('ts_speak')) $('ts_speak').checked = !!d.settings.speak;
  $('tr_none').hidden = d.trips.length > 0;
  if (document.activeElement && $('tr_list').contains(document.activeElement)) return;
  const key = JSON.stringify(d.trips);
  if (key === trKey) return;
  trKey = key;
  $('tr_list').replaceChildren(...d.trips.map((t) => {
    const delay = fieldIn(String(t.delay_min), '0', 'Delay in minutes', { type: 'number', style: 'width:5em' });
    const gate = fieldIn(t.gate, 'Gate', 'Gate', { style: 'width:5em' });
    const plat = fieldIn(t.platform, 'Platform', 'Platform', { style: 'width:6em' });
    const saveBtn = el('button', { className: 'btn', type: 'button', textContent: 'Save',
      onclick: () => act(() => postJson('/api/travel', { id: t.id, delay_min: parseInt(delay.value, 10) || 0, gate: gate.value, platform: plat.value }), 'Trip updated') });
    const rm = el('button', { className: 'btn quiet', type: 'button', textContent: 'Remove' });
    tapTwice(rm, 'Remove', () => act(() => del('/api/travel?id=' + t.id), 'Trip removed'));
    const where = [t.origin, t.destination].filter(Boolean).join(' → ');
    const spots = [t.terminal && 'Terminal ' + t.terminal, t.gate && 'Gate ' + t.gate, t.platform && 'Platform ' + t.platform].filter(Boolean).join(' · ');
    return el('div', { className: 'item' },
      el('span', {}, el('b', { textContent: t.code || t.title }), el('small', { textContent: ' ' + where }), el('br'),
        el('small', { textContent: clock(t.depart) + (spots ? ' · ' + spots : '') + ' · ' + t.status + ' · ' + t.countdown })),
      el('span', { className: 'actions' }, el('small', { textContent: 'Delay' }), delay, gate, plat, saveBtn, rm));
  }));
};

// ---- Study & Flashcards
let stSlug = null, stKey = '';
function stCardRow(c) {
  const row = el('div', { className: 'item' });
  row.dataset.id = c.id || '';
  const rm = el('button', { className: 'btn quiet', type: 'button', textContent: 'Remove', onclick: () => row.remove() });
  row.append(el('span', { style: 'display:flex;gap:8px;flex:1;flex-wrap:wrap' },
    fieldIn(c.question, 'Question', 'Question', { maxLength: 300, style: 'flex:1;min-width:10em' }),
    fieldIn(c.answer, 'Answer', 'Answer', { maxLength: 300, style: 'flex:1;min-width:10em' })), el('span', { className: 'actions' }, rm));
  return row;
}
function stOpenEditor(deck) {
  stSlug = deck ? deck.slug : null;
  $('st_edit_title').textContent = deck ? deck.title : 'New deck';
  $('st_title').value = deck ? deck.title : '';
  $('st_lang').value = deck && deck.language ? deck.language : 'English';
  $('st_cards').replaceChildren(...(deck ? deck.cards : [{}]).map(stCardRow));
  $('st_edit').hidden = false;
  $('st_edit').scrollIntoView({ behavior: 'smooth', block: 'nearest' });
}
$('st_new').addEventListener('click', () => stOpenEditor(null));
$('st_add_card').addEventListener('click', () => $('st_cards').append(stCardRow({})));
$('st_close').addEventListener('click', () => { $('st_edit').hidden = true; stSlug = null; });
$('st_save').addEventListener('click', async () => {
  const cards = [...$('st_cards').children].map((row) => {
    const [q, a] = row.querySelectorAll('input');
    const c = { question: q.value, answer: a.value };
    if (row.dataset.id) c.id = Number(row.dataset.id);
    return c;
  });
  const body = { title: $('st_title').value, language: $('st_lang').value, cards };
  if (stSlug) body.slug = stSlug;
  const d = await act(() => postJson('/api/study/decks', body), 'Deck saved');
  if (d) { stKey = ''; stOpenEditor(d); }
});
LOADERS.study = async () => {
  const d = await api('/api/study/decks');
  $('st_none').hidden = d.decks.length > 0;
  const key = JSON.stringify(d.decks);
  if (key === stKey) return;
  stKey = key;
  $('st_list').replaceChildren(...d.decks.map((x) => {
    const rm = el('button', { className: 'btn quiet', type: 'button', textContent: 'Delete' });
    tapTwice(rm, 'Delete', async () => {
      if (await act(() => del('/api/study/decks?slug=' + encodeURIComponent(x.slug)), 'Deck deleted') && stSlug === x.slug) { $('st_edit').hidden = true; stSlug = null; }
    });
    return el('div', { className: 'item' },
      el('span', {}, el('b', { textContent: x.title }), el('small', { textContent: ' ' + x.language + ' · ' + x.cards + ' card' + (x.cards === 1 ? '' : 's') + ' · ' + x.due + ' due' })),
      el('span', { className: 'actions' }, el('button', { className: 'btn', type: 'button', textContent: 'Open', onclick: async () => {
        try { stOpenEditor(await api('/api/study/decks?slug=' + encodeURIComponent(x.slug))); } catch (e) { toast(e.message, true); }
      } }), rm));
  }));
};

// ---- Backup
$('bk_save').addEventListener('click', () => act(() => postJson('/api/backup/config', { enabled: $('bk_enabled').checked, time: $('bk_time').value, mode: $('bk_mode').value, remote: $('bk_remote').value }), 'Backup settings saved'));
$('bk_run').addEventListener('click', async () => {
  if (await act(() => postJson('/api/backup/run', {}), 'Backup started')) $('bk_run').disabled = true;
});
LOADERS.backup = async () => {
  const b = await api('/api/backup/status');
  if (idle('bk_enabled')) $('bk_enabled').checked = b.enabled;
  if (idle('bk_time')) $('bk_time').value = b.time;
  if (idle('bk_mode')) $('bk_mode').value = b.mode;
  if (idle('bk_remote')) $('bk_remote').value = b.remote;
  $('bk_last').textContent = b.last_run ? ' ' + clock(b.last_run) : ' never';
  $('bk_status').textContent = b.running ? 'Running…' : b.last_status;
  $('bk_status').classList.toggle('warn', !b.running && !b.last_ok && !!b.last_run);
  $('bk_run').disabled = b.running;
  try { const u = await api('/api/backup/usage'); $('bk_usage').textContent = u.text; $('bk_usage').classList.toggle('warn', u.archive_bytes > u.cap_bytes); } catch (e) { $('bk_usage').textContent = ''; }
};

// ---- Health: what failed, when and why; the numbers; the self-test
const healthRow = (cells) => el('div', { className: 'row' }, ...cells);
LOADERS.health = async () => {
  const h = await api('/api/health');
  $('hl_summary').textContent = h.summary;
  const nums = $('hl_numbers'); nums.replaceChildren(...h.numbers.map(([k, v]) => tile(k, v)));
  const list = $('hl_list');
  list.replaceChildren(...(h.problems.length ? h.problems.map((p) => healthRow([
    el('span', { className: 'label', textContent: p.kind }, el('small', { textContent: ' ' + p.when })),
    el('b', { textContent: p.text, className: p.kind === 'Restart' ? '' : 'warn' })])) : [el('p', { className: 'note', textContent: 'Nothing has failed. If something does, it appears here with the time and the reason.' })]));
};
$('hl_selftest').addEventListener('click', async () => {
  $('hl_selftest').disabled = true;
  try {
    const t = await api('/api/selftest');
    $('hl_self_summary').textContent = t.summary;
    $('hl_self').replaceChildren(...t.items.map((i) => healthRow([
      el('span', { className: 'label', textContent: i.label }, el('small', { textContent: ' ' + i.detail })),
      el('b', { textContent: i.status === 'Ok' ? 'OK' : i.status === 'Unavailable' ? 'Not available' : i.status === 'NotTested' ? 'Not tested' : i.status === 'Timeout' ? 'Timed out' : i.status, className: (i.status === 'Failed' || i.status === 'Timeout') ? 'warn' : '' })])));
  } catch (e) { toast(e.message, true); }
  $('hl_selftest').disabled = false;
});


// ---- Radar: live arc, automation switches, pet log, sleep log
const RADAR_LABELS = {
  camera_gate: ['Camera power gate', 'Heavy camera work stops while the room is empty'],
  desk_sleep: ['Desk sleep', 'Put the screen to sleep when the desk has been empty for two minutes'],
  dark_wake: ['Dark-room wake', 'Wake as a dim night clock when someone comes into a dark room'],
  distance_ui: ['Distance-aware screen', 'Bigger clock from afar, touch controls up close'],
  follow_me_music: ['Follow-me music', 'Pause when you leave, resume when you come back'],
  meeting_auto_stop: ['Stop meeting when the room is empty', 'Stops and summarizes after 3 minutes alone'],
  hold_notifications: ['Hold notifications until you are near', 'Gentle nudges wait until someone is closer than 1.5 m'],
  sleep_sound_auto_off: ['Sleep sounds off when you sleep', 'Stops after 25 minutes of stillness and logs the night'],
  bed_check: ['Anti-oversleep bed check', 'Rings again if you are still in bed after the alarm'],
  break_nudger: ['Desk break nudge', 'A reminder after an hour at the desk'],
  adaptive_volume: ['Distance-adaptive voice volume', 'Quieter up close, louder across the room'],
  pet_log: ['Pet sighting log', 'Keeps the last 50 times a dog or cat was seen'],
};
const KIND_NAMES = { empty: 'Nobody', person: 'Person', dog: 'Dog', cat: 'Cat', other: 'Something else', unknown_dark: 'Unknown (dark room)' };
const SVGNS = 'http://www.w3.org/2000/svg';
function svgEl(name, attrs, text) {
  const e = document.createElementNS(SVGNS, name);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  if (text) e.textContent = text;
  return e;
}
// A half circle, the sensor at the bottom centre. The radar knows distance only, not direction,
// so the dots sit on the middle line, the moving one a little to the left.
function drawRadarArc(r) {
  const svg = $('radar_arc'), cx = 160, cy = 168, R = 150, max = r.max_distance_cm || 300;
  const parts = [];
  for (let i = 1; i <= 4; i++) {
    const rr = R * i / 4;
    parts.push(svgEl('path', { d: `M ${cx - rr} ${cy} A ${rr} ${rr} 0 0 1 ${cx + rr} ${cy}`, fill: 'none', stroke: 'currentColor', 'stroke-opacity': 0.18, 'stroke-width': 1 }));
    parts.push(svgEl('text', { x: cx + rr - 2, y: cy - 3, 'font-size': 8, fill: 'currentColor', 'fill-opacity': 0.5, 'text-anchor': 'end' }, Math.round(max * i / 4) + ' cm'));
  }
  parts.push(svgEl('line', { x1: cx, y1: cy, x2: cx, y2: cy - R, stroke: 'currentColor', 'stroke-opacity': 0.12 }));
  parts.push(svgEl('circle', { cx, cy, r: 4, fill: 'currentColor' }));
  const dot = (t, dx, colour, label) => {
    if (!t) return;
    const rr = Math.min(R, R * t.distance_cm / max), a = (90 + dx) * Math.PI / 180;
    parts.push(svgEl('circle', { cx: cx + rr * Math.cos(a), cy: cy - rr * Math.sin(a), r: 7 + Math.min(8, t.energy / 12), fill: colour, 'fill-opacity': 0.75 }));
    parts.push(svgEl('text', { x: cx + rr * Math.cos(a), y: cy - rr * Math.sin(a) + 3, 'font-size': 8, 'text-anchor': 'middle', fill: '#fff' }, label));
  };
  dot(r.stationary, -6, '#6b7a99', 'S');
  dot(r.moving, 6, 'var(--accent)', 'M');
  if (r.present) parts.push(svgEl('text', { x: cx, y: 16, 'font-size': 13, 'text-anchor': 'middle', fill: 'currentColor' }, KIND_NAMES[r.target] || r.target));
  svg.replaceChildren(...parts);
}
const radarRows = (list, fmt) => list.map((x) => el('div', { className: 'item' }, el('div', { className: 'main' }, el('b', { textContent: fmt(x)[0] }), el('small', { textContent: fmt(x)[1] }))));
LOADERS.radar = async () => {
  const r = await api('/api/radar');
  $('radar_none').hidden = r.online; $('radar_arc').hidden = !r.online;
  if (r.online) drawRadarArc(r);
  $('radar_tiles').replaceChildren(
    tile('Status', !r.online ? 'No radar' : r.suspended ? 'Off (travel mode)' : r.present ? 'Someone is here' : 'Empty'),
    tile('Target', r.present ? (KIND_NAMES[r.target] || r.target) : '–'),
    tile('Distance', r.distance_cm == null ? '–' : r.distance_cm + ' cm'),
    tile('Moving', r.moving ? r.moving.distance_cm + ' cm' : '–'),
    tile('Still', r.stationary ? r.stationary.distance_cm + ' cm' : '–'),
    tile('Held notifications', String(r.held_notifications)));
  const box = $('radar_toggles');
  if (box.dataset.built !== '1') {
    box.dataset.built = '1';
    box.replaceChildren(...Object.entries(RADAR_LABELS).map(([key, [name, hint]]) => {
      const input = el('input', { type: 'checkbox', id: 'rt_' + key, ariaLabel: name });
      input.addEventListener('change', async () => { if (!await save('/api/radar', { [key]: input.checked })) input.checked = !input.checked; });
      return el('div', { className: 'row' }, el('span', { className: 'label' }, name, el('small', { textContent: hint })), el('label', { className: 'switch' }, input, el('span')));
    }));
  }
  for (const key of Object.keys(RADAR_LABELS)) if (idle('rt_' + key)) $('rt_' + key).checked = !!r.toggles[key];
  $('pet_none').hidden = r.pet_log.length > 0;
  $('pet_list').replaceChildren(...radarRows(r.pet_log, (p) => [p.kind === 'dog' ? 'Dog' : 'Cat', p.time]));
  $('sleep_none').hidden = r.sleep_log.length > 0;
  $('sleep_list').replaceChildren(...radarRows(r.sleep_log, (s) => [s.date + ': still from ' + s.still_from, s.still_minutes + ' minutes' + (s.sound ? ', ' + s.sound + ' stopped' : '')]));
};
// The arc moves, so this tab refreshes once a second while it is open.
setInterval(() => { if (!$('tab-radar').hidden) LOADERS.radar().catch(() => {}); }, 1000);

// ===== Network, watchdog, messages and PC link =====
{
  const dot = (state) => el('span', { className: 'dot ' + state });
  const yn = (v) => v ? 'yes' : 'no';
  async function netAction(path, body, msg) { return act(() => postJson(path, body), (r) => (r && r.message) || msg); }

  $('hs_off').onclick = () => netAction('/api/net/hotspot', { on: false }, 'Hotspot off');
  $('hs_on').onclick = () => netAction('/api/net/hotspot', { on: true }, 'Hotspot on');
  for (const a of ['on', 'off', 'refresh']) $('ad_' + a).onclick = () => netAction('/api/net/adblock', { action: a }, 'Ad-block ' + a);
  $('ex_on').onclick = () => netAction('/api/net/exitnode', { on: true }, 'Exit node on');
  $('ex_off').onclick = () => netAction('/api/net/exitnode', { on: false }, 'Exit node off');
  $('git_sync').onclick = () => act(() => postJson('/api/pc/git-sync', {}), 'Git sync requested');

  let wdList = [];
  const saveWd = (list) => act(() => postJson('/api/watchdog', { servers: list }), 'Saved');
  $('wd_add').onclick = () => {
    const s = { name: $('wd_name').value.trim(), kind: $('wd_kind').value, target: $('wd_target').value.trim(), enabled: true };
    saveWd(wdList.concat([s])).then(() => { $('wd_name').value = ''; $('wd_target').value = ''; });
  };
  $('wd_now').onclick = () => act(() => postJson('/api/watchdog', { check_now: true }), 'Checking now');

  LOADERS.net = async () => {
    const [n, w] = await Promise.all([api('/api/net'), api('/api/watchdog')]);
    const r = n.route;
    $('net_tiles').replaceChildren(
      tile('Default route', r ? r.active + (r.dev ? ' (' + r.dev + ')' : '') : 'unknown'),
      tile('Gateway', (r && r.gateway) || '-'),
      tile('Ethernet', r ? (r.ethernet_up ? 'up' : 'down') : '-'),
      tile('Wi-Fi', r ? (r.wifi_up ? 'up' : 'down') : '-'));
    $('net_note').textContent = r ? (r.on_backup ? 'The cable is out: Wi-Fi is carrying the traffic.' : '') : 'Route information is not available on this machine.';
    const h = n.hotspot, s = h.status;
    $('hs_state').textContent = !h.available ? 'Hotspot control is not available on this machine.' : s ? (s.on ? 'The hotspot is on.' : 'The hotspot is off.') : (h.error || '');
    $('hs_off').disabled = $('hs_on').disabled = !h.available;
    $('hs_info').hidden = !h.available;
    if (h.available) {
      $('hs_tiles').replaceChildren(tile('Network name', h.ssid), tile('Password', h.password));
      if (!$('wifi_qr').dataset.ssid || $('wifi_qr').dataset.ssid !== h.ssid + h.password) { $('wifi_qr').src = '/api/net/wifi-qr.png?' + Date.now(); $('wifi_qr').dataset.ssid = h.ssid + h.password; }
      $('wifi_qr').hidden = false;
    }
    const clients = (s && s.clients) || [];
    $('hs_none').hidden = clients.length > 0;
    $('hs_clients').replaceChildren(...clients.map((c) => el('div', { className: 'item' }, el('div', { className: 'main' }, el('b', { textContent: c.ip || c.mac }), el('small', { textContent: c.mac })))));
    $('ad_state').textContent = s && s.adblock != null ? 'Ad-block is ' + (s.adblock ? 'on (' + (s.adblock_entries || 0) + ' entries)' : 'off') + '.' : 'Ad-block: not available.';
    $('ex_state').textContent = s && s.exit_node != null ? 'Tailscale exit node: ' + (s.exit_node ? 'advertised' : 'not advertised') + '.' : 'Tailscale exit node: not available.';
    for (const id of ['ad_on', 'ad_off', 'ad_refresh', 'ex_on', 'ex_off']) $(id).disabled = !h.available;
    const u = n.usb;
    $('usb_tiles').replaceChildren(tile('usb0', u.present ? (u.up ? 'up' : 'down') : 'not on this device'), tile('PC reachable', yn(u.peer)));
    wdList = w.servers.map((x) => ({ name: x.name, kind: x.kind, target: x.target, enabled: x.enabled }));
    $('wd_list').replaceChildren(...w.servers.map((x, i) => el('div', { className: 'item' },
      dot(x.state),
      el('div', { className: 'main' }, el('b', { textContent: x.name + ' (' + x.kind + ')' }),
        el('small', { textContent: x.target + ' - ' + x.state + (x.detail ? ': ' + x.detail : '') + (x.down_for ? ' (down ' + x.down_for + ')' : '') + (x.cert_days != null ? ', certificate ' + x.cert_days + ' days' : '') })),
      el('button', { className: 'btn quiet', type: 'button', textContent: x.enabled ? 'Pause' : 'Enable', onclick: () => saveWd(wdList.map((y, j) => j === i ? { ...y, enabled: !y.enabled } : y)) }),
      el('button', { className: 'btn quiet', type: 'button', textContent: 'Remove', onclick: () => saveWd(wdList.filter((_, j) => j !== i)) }))));
  };

  $('pc_send').onclick = () => { const t = $('pc_chat').value.trim(); if (t) act(() => postJson('/api/pc/chat', { text: t }), 'Sent').then(() => { $('pc_chat').value = ''; }); };
  $('pc_shot').onclick = () => act(() => postJson('/api/pc/screenshot', {}), 'Screenshot requested');
  $('pc_nl_on').onclick = () => act(() => postJson('/api/pc/nightlight', { on: true }), 'Night light on');
  $('pc_nl_off').onclick = () => act(() => postJson('/api/pc/nightlight', { on: false }), 'Night light off');
  $('pc_bri').onclick = () => act(() => postJson('/api/pc/brightness', { output: $('pc_out').value.trim() || 'DP-1', percent: +$('pc_pct').value }), 'Brightness sent');
  $('find_phone').onclick = () => act(() => postJson('/api/ntfy', { action: 'find_phone' }), 'Ringing your phone');
  $('ntfy_test').onclick = () => act(() => postJson('/api/ntfy', { action: 'test' }), 'Test push sent');

  LOADERS.msg = async () => {
    const [pc, clip, nt, mx, later] = await Promise.all([api('/api/pc'), api('/api/clipboard'), api('/api/ntfy'), api('/api/matrix'), api('/api/later')]);
    const t = pc.telemetry;
    $('pc_tiles').replaceChildren(
      tile('Link', !pc.enabled ? 'off (no token)' : pc.connected ? 'connected' : 'not connected'),
      tile('CPU', t && t.cpu_temp_c != null ? Math.round(t.cpu_temp_c) + ' C' : '-'),
      tile('GPU', t && t.gpu_temp_c != null ? Math.round(t.gpu_temp_c) + ' C' : '-'),
      tile('RAM', t ? Math.round(t.ram_used_mb / 1024 * 10) / 10 + ' / ' + Math.round(t.ram_total_mb / 1024) + ' GB' : '-'));
    for (const id of ['pc_send', 'pc_shot', 'pc_nl_on', 'pc_nl_off', 'pc_bri']) $(id).disabled = !pc.connected;
    $('drop_none').hidden = pc.drops.length > 0;
    $('drop_list').replaceChildren(...pc.drops.map((d) => el('div', { className: 'item' }, el('div', { className: 'main' }, el('b', { textContent: d.content }), el('small', { textContent: d.kind + ' - ' + d.time })))));
    $('clip_none').hidden = clip.entries.length > 0;
    $('clip_list').replaceChildren(...clip.entries.map((c) => el('div', { className: 'item' }, el('div', { className: 'main' }, el('b', { textContent: c })))));
    $('ntfy_state').textContent = nt.configured ? 'Push notifications are on.' : 'Push notifications are off: set [ntfy] server and topic.';
    $('find_phone').disabled = $('ntfy_test').disabled = !nt.configured;
    $('mx_state').textContent = !mx.configured ? 'Matrix is off: ' + (mx.note || '') : 'Matrix: ' + (mx.connected ? 'connected' : 'not connected') + (mx.last_error ? ' (' + mx.last_error + ')' : '') + '. Commands needing a password: ' + (mx.commands_enabled ? 'on' : 'off') + '.';
    $('mx_note').textContent = mx.configured ? (mx.encrypted_rooms.length ? 'Encrypted rooms are not supported and are not read: ' + mx.encrypted_rooms.join(', ') + '. ' : '') + 'Voice calls are not available yet; calls are rejected with a text.' : '';
    $('later_none').hidden = later.items.length > 0;
    $('later_list').replaceChildren(...later.items.map((i) => el('div', { className: 'item' },
      el('div', { className: 'main' }, el('b', { textContent: i.text }), el('small', { textContent: i.time })),
      el('button', { className: 'btn quiet', type: 'button', textContent: 'Delete', onclick: () => act(() => del('/api/later?id=' + i.id), 'Deleted') }))));
  };
}

// ===== Touchscreen slides: notification feed, cheat sheets, Stream Deck, watchlist =====
{
  const rm = (label, run) => el('button', { className: 'btn quiet', type: 'button', textContent: label, onclick: run });
  const when = (iso) => { const d = new Date(iso); return isNaN(d) ? '' : d.toLocaleString([], { weekday: 'short', hour: '2-digit', minute: '2-digit' }); };
  const KINDS = [['macro', 'PC macro'], ['wol', 'Wake PC'], ['restart_pc', 'Restart PC'], ['screenshot_qr', 'Screenshot to QR'], ['audio_switch', 'Switch audio output'], ['lock_pc', 'Lock PC']];
  let deck = [], icons = [], maxTiles = 12;

  const readFile = (f) => new Promise((ok, fail) => {
    const r = new FileReader();
    r.onload = () => ok(r.result);
    r.onerror = () => fail(new Error('Cannot read ' + f.name));
    if (/\.(md|txt)$/i.test(f.name)) r.readAsText(f); else r.readAsDataURL(f);
  });
  async function uploadSheets(files) {
    for (const f of files) {
      const data = await readFile(f);
      const body = /\.(md|txt)$/i.test(f.name) ? { name: f.name, text: data } : { name: f.name, data_base64: data };
      await act(() => postJson('/api/cheatsheets', body), 'Uploaded ' + f.name);
    }
  }
  $('sl_cs_file').onchange = (e) => { uploadSheets([...e.target.files]); e.target.value = ''; };
  $('sl_cs_drop').ondragover = (e) => e.preventDefault();
  $('sl_cs_drop').ondrop = (e) => { e.preventDefault(); uploadSheets([...e.dataTransfer.files]); };
  $('sl_notes_clear').onclick = () => act(() => del('/api/notifications'), 'Cleared');

  function tileRow(t, i) {
    const label = el('input', { type: 'text', value: t.label, maxLength: 24, ariaLabel: 'Label', oninput: (e) => { t.label = e.target.value; } });
    const icon = el('select', { ariaLabel: 'Icon', onchange: (e) => { t.icon = e.target.value; } },
      ...icons.map((n) => el('option', { value: n, textContent: n, selected: n === t.icon })));
    const color = el('input', { type: 'color', value: t.color || '#d99b5e', ariaLabel: 'Colour', oninput: (e) => { t.color = e.target.value; } });
    const macro = el('input', { type: 'text', value: (t.action && t.action.id) || '', placeholder: 'macro id', maxLength: 40, ariaLabel: 'Macro id', size: 12,
      oninput: (e) => { t.action = { kind: 'macro', id: e.target.value.trim() }; } });
    macro.hidden = t.action.kind !== 'macro';
    const kind = el('select', { ariaLabel: 'Action', onchange: (e) => {
      t.action = e.target.value === 'macro' ? { kind: 'macro', id: macro.value.trim() } : { kind: e.target.value };
      macro.hidden = e.target.value !== 'macro';
    } }, ...KINDS.map(([k, n]) => el('option', { value: k, textContent: n, selected: k === t.action.kind })));
    const move = (d) => { const j = i + d; if (j < 0 || j >= deck.length) return; [deck[i], deck[j]] = [deck[j], deck[i]]; drawDeck(); };
    return el('div', { className: 'item' }, el('div', { className: 'actions' }, label, icon, color, kind, macro),
      rm('Up', () => move(-1)), rm('Down', () => move(1)), rm('Remove', () => { deck.splice(i, 1); drawDeck(); }));
  }
  function drawDeck() {
    $('sl_deck').replaceChildren(...deck.map(tileRow));
    $('sl_deck_add').disabled = deck.length >= maxTiles;
  }
  $('sl_deck_add').onclick = () => {
    let n = deck.length + 1;
    while (deck.some((t) => t.id === 'tile' + n)) n++;
    deck.push({ id: 'tile' + n, label: 'New tile', icon: icons[0] || 'star', color: '#d99b5e', action: { kind: 'macro', id: '' } });
    drawDeck();
  };
  const showDeck = (r) => { deck = r.tiles; icons = r.icons; maxTiles = r.max_tiles; drawDeck(); };
  $('sl_deck_save').onclick = () => act(() => postJson('/api/deck', { tiles: deck }), 'Deck saved').then((r) => r && showDeck(r));
  $('sl_deck_reset').onclick = () => act(() => postJson('/api/deck', { reset: true }), 'Deck reset').then((r) => r && showDeck(r));

  const addTicker = () => {
    const s = $('sl_mk_symbol').value.trim();
    if (s) act(() => postJson('/api/watchlist', { symbol: s }), 'Added ' + s.toUpperCase()).then((r) => { if (r) $('sl_mk_symbol').value = ''; });
  };
  $('sl_mk_add').onclick = addTicker;
  $('sl_mk_symbol').onkeydown = (e) => { if (e.key === 'Enter') addTicker(); };

  LOADERS.slides = async () => {
    const [notes, sheets, dk, mk] = await Promise.all([api('/api/notifications'), api('/api/cheatsheets'), api('/api/deck'), api('/api/watchlist')]);
    $('sl_notes_none').hidden = notes.items.length > 0;
    $('sl_notes_clear').disabled = notes.items.length === 0;
    $('sl_notes').replaceChildren(...notes.items.map((n) => el('div', { className: 'item' },
      el('div', { className: 'main' }, el('b', { textContent: n.title }), el('small', { textContent: n.kind + ' - ' + when(n.at) + (n.text ? ' - ' + n.text : '') })),
      rm('Delete', () => act(() => del('/api/notifications?id=' + n.id), 'Deleted')))));
    $('sl_cs_none').hidden = sheets.sheets.length > 0;
    $('sl_cs_list').replaceChildren(...sheets.sheets.map((c) => el('div', { className: 'item' },
      el('div', { className: 'main' }, el('b', { textContent: c.title }), el('small', { textContent: c.name + ' - ' + mb(c.size).replace(/^0 MB$/, Math.max(1, Math.round(c.size / 1024)) + ' KB') })),
      el('a', { className: 'btn quiet', href: '/api/cheatsheets?raw=1&name=' + encodeURIComponent(c.name), target: '_blank', textContent: 'Open' }),
      rm('Remove', () => act(() => del('/api/cheatsheets?name=' + encodeURIComponent(c.name)), 'Removed')))));
    showDeck(dk);
    const upd = mk.updated ? new Date(mk.updated * 1000).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' }) : '';
    $('sl_mk_note').textContent = (upd ? (mk.stale ? 'Offline - values from ' : 'Updated ') + upd + '. ' : 'No quotes yet. ') + 'Quotes refresh only while the Markets slide was shown in the last 10 minutes. Up to ' + mk.max + ' tickers.';
    const quote = (sym) => mk.stocks.find((q) => q.symbol === sym);
    $('sl_mk_list').replaceChildren(...mk.watchlist.map((sym) => {
      const q = quote(sym);
      const info = q && q.at ? q.price.toFixed(2) + ' ' + (q.currency || '') + ' (' + (q.change_pct >= 0 ? '+' : '') + q.change_pct.toFixed(2) + '%)' : 'no data yet';
      return el('div', { className: 'item' }, el('div', { className: 'main' }, el('b', { textContent: sym }), el('small', { textContent: ((q && q.name) || '') + (q && q.name ? ' - ' : '') + info })),
        rm('Remove', () => act(() => del('/api/watchlist?symbol=' + encodeURIComponent(sym)), 'Removed ' + sym)));
    }));
  };
}

// ---- Daily helpers (services/web_daily.rs)
PACK_TABS.push(['daily', 'Daily', 'system']);
const dyRows = (list, build) => list.map(build);
const dyBtn = (text, fn, quiet = true) => el('button', { className: 'btn' + (quiet ? ' quiet' : ''), type: 'button', textContent: text, onclick: fn });
const dyItem = (title, sub, ...buttons) => el('div', { className: 'item' }, el('div', { className: 'main' }, el('b', { textContent: title }), el('small', { textContent: sub })), ...buttons);
const dyPost = (path, body, ok) => act(() => postJson(path, body), ok);
function dyWire() {
  if (dyWire.done) return; dyWire.done = true;
  $('dy_code_more').onclick = () => dyPost('/api/daily/code/extend', {}, 'Added 30 seconds');
  $('dy_drop_go').onclick = async () => { const t = $('dy_drop_text').value.trim(); if (t && await dyPost('/api/drop', { text: t }, 'Shown on the screen')) $('dy_drop_text').value = ''; };
  $('dy_note_go').onclick = async () => { const t = $('dy_note_text').value.trim(); if (t && await dyPost('/api/voicenotes', { kind: $('dy_note_kind').value, text: t }, (r) => r.delivered ? 'Sent to the PC inbox' : 'Saved, waiting for the PC')) $('dy_note_text').value = ''; };
  $('dy_pw_add').onclick = async () => {
    const url = $('dy_pw_url').value.trim(); if (!url) return;
    if (await dyPost('/api/pricewatch', { url, label: $('dy_pw_label').value, target_price: Number($('dy_pw_target').value) || 0, currency: $('dy_pw_cur').value }, 'Watching')) for (const id of ['dy_pw_url', 'dy_pw_label', 'dy_pw_target', 'dy_pw_cur']) $(id).value = '';
  };
  $('dy_pw_check').onclick = () => dyPost('/api/pricewatch/check', {}, 'Checking all items');
  $('dy_rc_go').onclick = async () => { $('dy_rc_go').disabled = true; toast('Reading the receipt…'); await dyPost('/api/receipts/capture', {}, (r) => r.message || 'Saved'); $('dy_rc_go').disabled = false; };
  $('dy_guest_show').onclick = () => dyPost('/api/guestwifi/show', {}, 'Shown on the HomePod');
  $('dy_bd_add').onclick = async () => {
    const name = $('dy_bd_name').value.trim(), d = $('dy_bd_date').value; if (!name || !d) { toast('Name and date please', true); return; }
    const [y, m, day] = d.split('-').map(Number);
    if (await dyPost('/api/birthdays', { name, month: m, day, year: $('dy_bd_year').checked ? y : null, check_in_days: Number($('dy_bd_check').value) || 0 }, 'Saved')) { $('dy_bd_name').value = ''; $('dy_bd_date').value = ''; $('dy_bd_check').value = ''; }
  };
  $('dy_call').onchange = () => dyPost('/api/callsign', { on: $('dy_call').checked }, null);
  $('dy_call_rec').onclick = () => dyPost('/api/callsign/record', {}, 'Meeting recorder started');
  $('dy_wi_add').onclick = async () => {
    const item = $('dy_wi_item').value.trim(), place = $('dy_wi_place').value.trim(); if (!item || !place) return;
    if (await dyPost('/api/whereis', { item, place, photo: $('dy_wi_photo').checked }, 'Remembered')) { $('dy_wi_item').value = ''; $('dy_wi_place').value = ''; }
  };
  const ask = async (show) => {
    const q = $('dy_q_text').value.trim(); if (!q) return;
    try { const r = show ? await postJson('/api/quick', { q }) : await api('/api/quick?q=' + encodeURIComponent(q)); $('dy_q_out').textContent = r.title + ': ' + r.lines.join(' | '); }
    catch (e) { $('dy_q_out').textContent = e.message; }
  };
  $('dy_q_go').onclick = () => ask(false); $('dy_q_show').onclick = () => ask(true);
  $('dy_q_text').addEventListener('keydown', (e) => { if (e.key === 'Enter') ask(false); });
  $('dy_news_go').onclick = async () => { $('dy_news_go').disabled = true; toast('Fetching the news…'); await act(() => postJson('/api/news/refresh', {}), 'Digest ready'); $('dy_news_go').disabled = false; };
}
LOADERS.daily = async () => {
  dyWire();
  const [code, drops, notes, pw, rc, gw, bd, call, wi, news, aw, vn] = await Promise.all([
    api('/api/daily/code'), api('/api/drop'), api('/api/voicenotes'), api('/api/pricewatch'), api('/api/receipts'), api('/api/guestwifi'),
    api('/api/birthdays'), api('/api/callsign'), api('/api/whereis'), api('/api/news'), api('/api/alarm-wake'), api('/api/voice-night'),
  ]);
  $('dy_code_state').textContent = !code.enabled ? 'The login code catcher is off.' : !code.mail_set_up ? 'Set up [email] and IMAP_PASSWORD to catch login codes.'
    : code.active ? 'A code from ' + code.service + ' is on the screen for ' + code.remaining_s + ' s.' : 'Waiting for a code' + (code.last_error ? ' (mail: ' + code.last_error + ')' : '.');
  $('dy_code_more').disabled = !code.active;
  $('dy_drop_none').hidden = drops.drops.length > 0;
  const last = drops.drops[0]; $('dy_drop_qr').hidden = !last; if (last) $('dy_drop_qr').src = '/api/drop/qr.png?id=' + last.id;
  $('dy_drop_list').replaceChildren(...dyRows(drops.drops, (d) => dyItem(d.text.slice(0, 120), d.time + ' - ' + d.kind, el('a', { className: 'btn quiet', textContent: 'QR', href: '/api/drop/qr.png?id=' + d.id, target: '_blank' }))));
  $('dy_clip_none').hidden = drops.clipboard.length > 0;
  $('dy_clip_list').replaceChildren(...dyRows(drops.clipboard.slice(0, 20), (c, i) => dyItem(c.slice(0, 120), '#' + i,
    dyBtn('Send back', () => dyPost('/api/clipboard/send', { index: i }, 'Sent to the PC')), el('a', { className: 'btn quiet', textContent: 'QR', href: '/api/clipboard/qr.png?index=' + i, target: '_blank' }))));
  $('dy_note_state').textContent = !notes.link_on ? 'The PC link is off: notes wait here (' + notes.waiting + ' waiting).' : notes.pc_connected ? 'PC connected. ' + notes.waiting + ' waiting, ' + notes.delivered + ' delivered.' : 'PC not connected: ' + notes.waiting + ' waiting, sent when it is back.';
  $('dy_pw_none').hidden = pw.items.length > 0;
  $('dy_pw_list').replaceChildren(...dyRows(pw.items, (i) => dyItem(i.label + (i.last_price != null ? ' - ' + i.last_price + ' ' + i.currency : ''),
    (i.target_price ? 'target ' + i.target_price + ' ' + i.currency + '; ' : '') + (i.in_stock === false ? 'out of stock; ' : i.in_stock ? 'in stock; ' : '') + (i.last_error ? i.last_error : i.last_checked ? 'checked ' + i.last_checked : 'not checked yet'),
    dyBtn('Check', () => dyPost('/api/pricewatch/check', { id: i.id }, 'Checked')), dyBtn('Remove', () => dyPost('/api/pricewatch/remove', { id: i.id }, 'Removed')))));
  $('dy_rc_none').hidden = rc.items.length > 0;
  $('dy_rc_list').replaceChildren(...dyRows(rc.items, (r) => dyItem(r.item + (r.store ? ' - ' + r.store : ''),
    r.purchase_date + (r.price != null ? ', ' + r.price + ' ' + r.currency : '') + '; ' + (r.warranty_end ? 'warranty until ' + r.warranty_end + (r.days_left < 0 ? ' (over)' : ' (' + r.days_left + ' days)') : 'no warranty saved'),
    r.has_image ? el('a', { className: 'btn quiet', textContent: 'Picture', href: '/api/receipts/image?id=' + r.id, target: '_blank' }) : '',
    dyBtn('Edit', async () => {
      const item = prompt('Item', r.item); if (item === null) return;
      const date = prompt('Purchase date (YYYY-MM-DD)', r.purchase_date); if (date === null) return;
      const months = prompt('Warranty months (0 = none)', r.warranty_months); if (months === null) return;
      await dyPost('/api/receipts/update', { id: r.id, item, purchase_date: date, warranty_months: Number(months) }, 'Saved');
    }), dyBtn('Delete', () => confirm('Delete this receipt? Its picture is moved to receipts/deleted.') && act(() => del('/api/receipts?id=' + r.id), 'Deleted')))));
  $('dy_guest_state').textContent = gw.configured ? 'Network ' + gw.ssid + (gw.security === 'nopass' ? ' (open)' : ', password ' + gw.password) : 'Not set up: add [guest_wifi] ssid, password and security to config.toml.';
  $('dy_guest_qr').hidden = !gw.configured; if (gw.configured && !$('dy_guest_qr').src) $('dy_guest_qr').src = '/api/guestwifi/qr.png';
  $('dy_guest_show').disabled = !gw.configured;
  $('dy_bd_none').hidden = bd.people.length > 0;
  $('dy_bd_list').replaceChildren(...dyRows(bd.people, (p) => dyItem(p.text, p.check_in_days ? 'check in every ' + p.check_in_days + ' days' + (p.last_contact ? ', last talked ' + p.last_contact : '') : 'no check-ins',
    dyBtn('Talked today', () => dyPost('/api/birthdays/contact', { id: p.id }, 'Noted')), dyBtn('Delete', () => confirm('Delete ' + p.name + '?') && act(() => del('/api/birthdays?id=' + p.id), 'Deleted')))));
  if (idle('dy_call')) $('dy_call').checked = call.on;
  $('dy_call_rec').disabled = call.recording_meeting;
  $('dy_call_note').textContent = call.on ? 'The sign is on (' + call.source + '). Plain notifications wait; music and alerts still work.' : 'The sign is off. The PC cannot switch it yet: only voice, this panel and the screen can.';
  $('dy_wi_none').hidden = wi.items.length > 0;
  $('dy_wi_list').replaceChildren(...dyRows(wi.items, (p) => dyItem(p.item + ': ' + p.place, p.time,
    p.has_photo ? el('a', { className: 'btn quiet', textContent: 'Picture', href: '/api/whereis/photo?id=' + p.id, target: '_blank' }) : '', dyBtn('Forget', () => act(() => del('/api/whereis?id=' + p.id), 'Forgotten')))));
  $('dy_news_state').textContent = news.digest ? 'Made ' + news.made + (news.written_by_claude ? '' : ' (headlines only: no Claude key)') + '. Kept ' + news.cache_minutes + ' minutes by voice requests.' : 'No digest yet. Ask "give me the news" or press Refresh.';
  $('dy_news_text').textContent = news.digest || '';
  $('dy_news_topics').textContent = 'Topics: ' + news.topics.join(', ') + '. Feeds are set under [news] in config.toml.';
  $('dy_aw_none').hidden = aw.alarms.length > 0;
  if (!$('dy_aw_list').contains(document.activeElement)) $('dy_aw_list').replaceChildren(...dyRows(aw.alarms, (a) => {
    const mins = el('input', { type: 'number', min: 0, max: 60, value: a.sunrise_minutes, ariaLabel: 'Sunrise minutes' }); mins.style.width = '70px';
    const gentle = el('input', { type: 'checkbox', checked: a.gentle_ramp, ariaLabel: 'Gentle alarm' });
    const saveIt = () => dyPost('/api/alarm-wake', { id: a.id, sunrise_minutes: Number(mins.value) || 0, gentle_ramp: gentle.checked }, 'Saved');
    mins.onchange = saveIt; gentle.onchange = saveIt;
    return el('div', { className: 'item' }, el('div', { className: 'main' }, el('b', { textContent: a.time + (a.label ? ' ' + a.label : '') }), el('small', { textContent: a.enabled ? 'on' : 'off' })),
      el('label', {}, 'Sunrise min ', mins), el('label', {}, ' Gentle ', gentle));
  }));
  $('dy_vn_state').textContent = !vn.enabled ? 'Off.' : 'On from ' + vn.start_hour + ':00 to ' + vn.end_hour + ':00' + (vn.when_dark ? ' and when the room is dark' : '') + '. Right now: ' + (vn.soft_now ? 'soft' : 'normal') + '.';
};

// ---- Library & AI (services/web_media.rs)
PACK_TABS.push(['lib', 'Library & AI', 'system']);
const mlBtn = (text, fn, quiet = true) => el('button', { className: 'btn' + (quiet ? ' quiet' : ''), type: 'button', textContent: text, onclick: fn });
const mlItem = (title, sub, ...buttons) => el('div', { className: 'item' }, el('div', { className: 'main' }, el('b', { textContent: title }), el('small', { textContent: sub })), ...buttons);
const mlPost = (path, body, ok) => act(() => postJson(path, body || {}), ok);
const mlTry = async (path) => { try { return await api(path); } catch (e) { return null; } };
const mlLeft = (until, now) => Math.max(0, Math.ceil((until - now) / 1000));
let mlSpeedDrag = false;
function mlWire() {
  if (mlWire.done) return; mlWire.done = true;
  const lockPost = async (path, body, okMsg) => { try { await postJson(path, body); toast(okMsg); } catch (e) { toast(e.message, true); } refresh(); };
  $('ml_unlock').onclick = async () => { const pin = $('ml_pin').value; $('ml_pin').value = ''; await lockPost('/api/lock/unlock', { pin }, 'Unlocked'); };
  $('ml_pin').onkeydown = (e) => { if (e.key === 'Enter') $('ml_unlock').click(); };
  $('ml_lock_now').onclick = () => lockPost('/api/lock/lock', {}, 'Locked');
  $('ml_guest_on').onclick = () => lockPost('/api/lock/guest', { on: true }, 'Guest mode on');
  $('ml_guest_off').onclick = () => lockPost('/api/lock/guest', { on: false }, 'Guest mode off');
  const setPin = async (nw) => { const old = $('ml_old_pin').value; $('ml_old_pin').value = ''; $('ml_new_pin').value = ''; await lockPost('/api/lock/pin', { old, new: nw }, nw ? 'PIN saved' : 'PIN removed'); };
  $('ml_set_pin').onclick = () => setPin($('ml_new_pin').value);
  $('ml_clear_pin').onclick = () => confirm('Remove the PIN? Nothing will be locked.') && setPin('');
  $('ml_save_opts').onclick = () => {
    const areas = [...document.querySelectorAll('#ml_areas input:checked')].map((b) => b.value);
    lockPost('/api/lock/options', { areas, auto_lock_minutes: Number($('ml_auto').value) || 0, face_unlock: $('ml_face').checked, lock_on_unknown_face: $('ml_unknown').checked,
      face_names: $('ml_names').value.split(',').map((s) => s.trim()).filter(Boolean) }, 'Saved');
  };
  $('ml_pl_pin').onclick = async () => { const u = $('ml_pl_url').value.trim(); if (u && await mlPost('/api/music/library/pin', { playlist: u }, 'Reading the playlist')) $('ml_pl_url').value = ''; };
  $('ml_play').onclick = () => mlPost('/api/music/library/play', {}, (r) => r.message || 'Playing');
  $('ml_sync').onclick = () => mlPost('/api/music/library/sync', {}, 'Sync started');
  $('ml_retry').onclick = () => mlPost('/api/music/library/retry', {}, 'Trying again');
  $('ml_cancel').onclick = () => mlPost('/api/music/library/cancel', {}, 'Queue cleared');
  $('ml_split').onchange = () => mlPost('/api/audio-route', { split: $('ml_split').checked }, 'Saved');
  $('ml_speed').oninput = () => { mlSpeedDrag = true; $('ml_speed_val').textContent = Number($('ml_speed').value).toFixed(2) + 'x'; };
  $('ml_speed').onchange = async () => { await mlPost('/api/speed', { speed: Number($('ml_speed').value) }, 'Saved'); mlSpeedDrag = false; };
  $('ml_lang').onchange = () => mlPost('/api/summary-language', { language: $('ml_lang').value }, 'Saved');
  for (const r of document.querySelectorAll('input[name=ml_ai]')) r.onchange = () => mlPost('/api/offline-ai/mode', { mode: r.value }, 'Saved');
  $('ml_ai_dl').onclick = () => mlPost('/api/offline-ai/download', {}, 'Download started');
  $('ml_ai_cancel').onclick = () => mlPost('/api/offline-ai/cancel', {}, 'Cancelled (it can be resumed)');
  $('ml_ai_del').onclick = () => confirm('Delete the downloaded model?') && mlPost('/api/offline-ai/delete', { mode: document.querySelector('input[name=ml_ai]:checked')?.value }, 'Deleted');
  $('ml_pc_go').onclick = async () => {
    $('ml_pc_go').disabled = true; $('ml_pc_a').textContent = 'Looking...';
    try { const r = await postJson('/api/pcscreen/ask', { question: $('ml_pc_q').value }); $('ml_pc_a').textContent = r.text; }
    catch (e) { $('ml_pc_a').textContent = ''; toast(e.message, true); }
    $('ml_pc_go').disabled = false;
  };
}
LOADERS.lib = async () => {
  mlWire();
  const [lk, lib, al, route, sp, sl, ai] = await Promise.all(['/api/lock', '/api/music/library', '/api/alarm-song', '/api/audio-route', '/api/speed', '/api/summary-language', '/api/offline-ai'].map(mlTry));
  if (lk) {
    const left = mlLeft(lk.lockout_until, lk.now);
    $('ml_lock_state').textContent = !lk.has_pin ? 'No PIN is set, so nothing is locked. Set a 4-digit PIN below.' : left > 0 ? 'Locked. The PIN pad is blocked for ' + left + ' seconds.' : lk.locked ? 'Locked: ' + lk.areas.join(', ') + ' are closed.' : 'Open.' + (lk.guest ? ' Guest mode.' : '');
    $('ml_lock_unlock_row').hidden = !lk.locked;
    $('ml_lock_now').disabled = !lk.has_pin || lk.locked;
    $('ml_old_pin').hidden = !(lk.has_pin && lk.locked);
    $('ml_clear_pin').hidden = !lk.has_pin;
    if (!$('tab-lib').contains(document.activeElement) || document.activeElement === document.body) {
      if (!$('ml_areas').children.length) $('ml_areas').replaceChildren(...lk.all_areas.map((a) => el('label', {}, el('input', { type: 'checkbox', value: a }), ' ' + a.replace('_', ' '))));
      for (const b of $('ml_areas').querySelectorAll('input')) b.checked = lk.areas.includes(b.value);
      $('ml_auto').value = lk.auto_lock_minutes; $('ml_face').checked = lk.face_unlock; $('ml_unknown').checked = lk.lock_on_unknown_face; $('ml_names').value = lk.face_names.join(', ');
    }
  }
  if (lib) {
    const i = lib.info;
    $('ml_lib_state').textContent = i.tracks + ' songs (' + i.pinned + ' pinned), ' + mb(i.bytes) + (i.budget_bytes ? ' of ' + mb(i.budget_bytes) + ' budget' : ', no size limit') + ', ' + mb(i.free_bytes) + ' free. Folder: ' + i.dir;
    $('ml_lib_bar').style.width = (i.budget_bytes ? Math.min(100, 100 * i.bytes / i.budget_bytes) : 0) + '%';
    $('ml_lib_dl').textContent = i.downloading ? 'Saving: ' + i.downloading + (i.progress ? ' ' + Math.round(i.progress * 100) + '%' : '') + (i.queued ? ', ' + i.queued + ' waiting' : '') : (i.queued ? i.queued + ' waiting' : '') + (i.failed ? ' ' + i.failed + ' failed' : '');
    $('ml_server').textContent = i.server_kind ? 'Music server (' + i.server_kind + '): ' + i.server + (i.last_sync ? '. Last sync ' + i.last_sync : '') : 'No music server is set. Add [music_server] to config.toml (kind subsonic or rsync) and MUSIC_SERVER_PASSWORD to secrets.toml.';
    $('ml_sync').disabled = !i.server_kind;
    $('ml_q_none').hidden = lib.queue.length > 0;
    $('ml_q_list').replaceChildren(...lib.queue.map((q) => mlItem(q.title, q.state + (q.pin ? ', pinned' : '') + (q.bytes_total ? ' ' + Math.round(100 * q.bytes_done / q.bytes_total) + '%' : '') + (q.tries ? ', try ' + q.tries : '') + (q.error ? ': ' + q.error : ''))));
    $('ml_pls').replaceChildren(...lib.playlists.map((u) => mlItem(u, 'pinned playlist', mlBtn('Unpin', () => mlPost('/api/music/library/unpin', { playlist: u }, 'Unpinned')))));
    $('ml_t_none').hidden = lib.tracks.length > 0;
    $('ml_t_list').replaceChildren(...lib.tracks.map((t) => mlItem(t.title, (t.artist ? t.artist + ' - ' : '') + mb(t.bytes) + (t.pinned ? ', pinned' : ''),
      mlBtn(t.pinned ? 'Unpin' : 'Pin', () => t.pinned ? mlPost('/api/music/library/unpin', { id: t.id }, 'Unpinned') : mlPost('/api/music/library/pin', t, 'Pinned')),
      mlBtn('Remove', () => confirm('Remove this song from the device?') && mlPost('/api/music/library/remove', { id: t.id }, 'Removed')))));
  }
  if (al) {
    $('ml_al_none').hidden = al.alarms.length > 0;
    if (!$('ml_al_list').contains(document.activeElement)) $('ml_al_list').replaceChildren(...al.alarms.map((a) => {
      const mode = el('select', { ariaLabel: 'Song mode' }, el('option', { value: 'off', textContent: a.mode === 'off' && a.music_query ? 'Search: ' + a.music_query : 'No fresh song' }), el('option', { value: 'library', textContent: 'Fresh from the offline library' }), el('option', { value: 'playlist', textContent: 'Fresh from a playlist' }));
      mode.value = a.mode === 'fresh' ? a.source : 'off';
      const pl = el('input', { type: 'text', value: a.playlist, placeholder: 'Playlist link or "favorites"', ariaLabel: 'Playlist' }); pl.hidden = mode.value !== 'playlist';
      const save = () => { pl.hidden = mode.value !== 'playlist'; mlPost('/api/alarm-song', { id: a.id, mode: mode.value === 'off' ? 'off' : 'fresh', source: mode.value, playlist: pl.value }, 'Saved'); };
      mode.onchange = save; pl.onchange = save;
      return el('div', { className: 'item' }, el('div', { className: 'main' }, el('b', { textContent: a.time + (a.label ? ' ' + a.label : '') }), el('small', { textContent: (a.enabled ? 'on' : 'off') + ', ' + al.library_tracks + ' offline songs' })), mode, pl);
    }));
  }
  if (route) {
    if (idle('ml_split')) $('ml_split').checked = route.split;
    $('ml_route').textContent = route.headphone ? 'Headphones: ' + route.headphone + (route.speaker ? '. Speaker: ' + route.speaker : '') : 'No Bluetooth headphones are connected (or PipeWire is not available): everything plays on the speaker.';
  }
  if (sp && !mlSpeedDrag) { $('ml_speed').value = sp.speed; $('ml_speed_val').textContent = sp.speed.toFixed(2) + 'x'; }
  if (sl && idle('ml_lang')) $('ml_lang').value = sl.default;
  if (ai) {
    const cur = ai.current;
    for (const r of document.querySelectorAll('input[name=ml_ai]')) if (idle(r.id || 'ml_ai_dl')) r.checked = r.value === cur.mode;
    $('ml_ai_state').textContent = cur.mode === 'off' ? 'Off. Nothing is loaded and no memory is used.' : cur.model + ': ' + (cur.downloaded ? 'downloaded' : 'not downloaded, ' + cur.size_text) + (cur.loaded ? ', running now' : ', not loaded') + '. About ' + cur.ram_mb + ' MB of memory while running. ' + mb(cur.free_bytes) + ' free.';
    $('ml_ai_bar').style.width = Math.round(100 * cur.progress) + '%';
    $('ml_ai_dl').disabled = cur.mode === 'off' || cur.downloaded || cur.downloading;
    $('ml_ai_cancel').disabled = !cur.downloading; $('ml_ai_del').disabled = !cur.downloaded;
    $('ml_ai_note').textContent = (cur.error ? cur.error + '. ' : '') + (cur.llama_server_found ? '' : 'llama-server (llama.cpp) is not installed on this device. ') + (cur.mode !== 'off' && !cur.downloaded ? 'Checking the exact size...' : '');
    if (cur.mode !== 'off' && !cur.downloaded && !cur.size_exact) mlTry('/api/offline-ai/size?mode=' + cur.mode).then((r) => { if (r && r.exact) $('ml_ai_state').textContent = cur.model + ': not downloaded, ' + r.size_text + '. About ' + cur.ram_mb + ' MB of memory while running.'; $('ml_ai_note').textContent = (cur.llama_server_found ? '' : 'llama-server (llama.cpp) is not installed on this device. '); });
  }
};
setInterval(() => { if (!$('tab-lib').hidden) LOADERS.lib().catch(() => {}); }, 2000);

// ---- Tools tab (services/web_tools.rs)
PACK_TABS.push(['tools', 'Tools', 'system']);
const tlPost = (path, body, ok) => act(() => postJson(path, body), ok);
const tlBtn = (text, fn) => el('button', { className: 'btn quiet', type: 'button', textContent: text, onclick: fn });
const tlItem = (title, sub, ...buttons) => el('div', { className: 'item' }, el('div', { className: 'main' }, el('b', { textContent: title }), el('small', { textContent: sub })), ...buttons);
const tlMin = (s) => Math.floor(s / 60) + ' min';
function tlWire() {
  if (tlWire.done) return; tlWire.done = true;
  $('tl_tun_add').onclick = async () => {
    const kind = $('tl_tun_kind').value;
    const spec = { name: $('tl_tun_name').value, host: $('tl_tun_host').value, user: $('tl_tun_user').value, port: Number($('tl_tun_port').value) || 22, expose: $('tl_tun_expose').checked,
      key_path: $('tl_tun_key').value.trim(),
      forwards: [{ kind, bind: $('tl_tun_bind').value, target: kind === 'dynamic' ? '' : $('tl_tun_target').value }] };
    await tlPost('/api/tunnels', spec, 'Saved');
  };
  $('tl_qr_go').onclick = () => tlPost('/api/qrscan/start', {}, 'Hold a code in front of the camera');
  $('tl_qr_stop').onclick = () => tlPost('/api/qrscan/cancel', {}, null);
  $('tl_cin_scan').onclick = () => tlPost('/api/cinema/scan', {}, 'Scanning');
  $('tl_cin_pause').onclick = () => tlPost('/api/cinema/ctl', { action: 'toggle' }, null);
  $('tl_cin_back').onclick = () => tlPost('/api/cinema/ctl', { action: 'seek', value: -30 }, null);
  $('tl_cin_fwd').onclick = () => tlPost('/api/cinema/ctl', { action: 'seek', value: 30 }, null);
  $('tl_cin_next').onclick = () => tlPost('/api/cinema/ctl', { action: 'next' }, null);
  $('tl_cin_stop').onclick = () => tlPost('/api/cinema/ctl', { action: 'stop' }, null);
  $('tl_wiki_go').onclick = async () => {
    try {
      const r = await api('/api/wiki/search?pack=' + encodeURIComponent($('tl_wiki_pack').value) + '&q=' + encodeURIComponent($('tl_wiki_q').value));
      const pack = $('tl_wiki_pack').value;
      $('tl_wiki_hits').replaceChildren(...r.hits.map((h) => tlItem(h.title, pack === 'man' ? h.snippet : '', tlBtn('Read', async () => {
        try { $('tl_wiki_text').textContent = (await api('/api/wiki/article?pack=' + encodeURIComponent(pack) + '&key=' + encodeURIComponent(pack === 'man' ? h.title : h.snippet))).text; } catch (e) { toast(e.message, true); }
      }))));
    } catch (e) { toast(e.message, true); }
  };
  $('tl_chars_copy').onclick = () => tlPost('/api/chars/action', { action: 'copy' }, 'Copied to the drop list');
  $('tl_chars_pc').onclick = () => tlPost('/api/chars/action', { action: 'pc' }, 'Sent to the PC');
  $('tl_chars_back').onclick = () => tlPost('/api/chars/action', { action: 'backspace' }, null);
  $('tl_chars_clear').onclick = () => tlPost('/api/chars/action', { action: 'clear' }, null);
  $('tl_hs_off').onclick = () => confirm('Switch the hotspot off? Devices connected to it lose their Wi-Fi.') && tlPost('/api/hotspot/off', {}, 'Switching off');
  $('tl_net_refresh').onclick = () => tlPost('/api/nettest/refresh', {}, null);
  $('tl_net_speed').onclick = () => tlPost('/api/nettest/speed', {}, 'Speed test started');
  $('tl_net_scan').onclick = () => tlPost('/api/nettest/scan', {}, 'Looking for devices');
  $('tl_db_toggle').onclick = () => tlPost('/api/dbmeter', { on: $('tl_db_toggle').textContent === 'Start' }, null);
  $('tl_db_cal').onclick = () => tlPost('/api/dbmeter/calibrate', { reference_db: Number($('tl_db_ref').value) }, 'Calibrating');
  $('tl_mx_mon').onchange = () => tlPost('/api/mixer/monitor', { percent: Number($('tl_mx_mon').value) }, null);
  $('tl_mx_nl').onchange = () => tlPost('/api/mixer/nightlight', { on: $('tl_mx_nl').checked, temperature: 4500 }, null);
  $('tl_mx_pcnl').onchange = () => tlPost('/api/mixer/pc/nightlight', { on: $('tl_mx_pcnl').checked, temperature: 4500 }, null);
}
let tlCharsDone = false;
LOADERS.tools = async () => {
  tlWire();
  const [tun, qr, cin, wiki, chars, usb, hs, net, db, mx] = await Promise.all(['tunnels', 'qrscan', 'cinema', 'wiki', 'chars', 'usb', 'hotspot', 'nettest', 'dbmeter', 'mixer'].map((p) => api('/api/' + p)));
  $('tl_tun_none').hidden = tun.tunnels.length > 0;
  $('tl_tun_list').replaceChildren(...tun.tunnels.map((t) => tlItem(t.spec.name + (t.running ? ' (running)' : ''), t.spec.user + '@' + t.spec.host + ':' + t.spec.port + ' · ' + t.spec.forwards.map((f) => f.kind + ' ' + f.bind + (f.target ? ' > ' + f.target : '')).join(', ') + (t.last_error ? ' · ' + t.last_error : ''),
    t.running ? tlBtn('Stop', () => tlPost('/api/tunnels/stop', { id: t.spec.id }, 'Stopping')) : tlBtn('Start', () => tlPost('/api/tunnels/start', { id: t.spec.id }, 'Starting')),
    tlBtn('Delete', () => confirm('Delete tunnel ' + t.spec.name + '?') && act(() => del('/api/tunnels?id=' + t.spec.id), 'Deleted')))));
  $('tl_qr_text').textContent = qr.last ? qr.last.text : '';
  $('tl_qr_actions').replaceChildren(...(qr.last ? qr.last.actions : []).map((a) => tlBtn(a.label, () => tlPost('/api/qrscan/action', { action: a.id }, 'Done'))));
  const pb = cin.playback;
  $('tl_cin_state').textContent = !cin.library.available ? 'mpv is not available on this machine.' : pb.state === 'stopped' ? 'Nothing is playing.' : (pb.item ? pb.item.title : '') + ' · ' + pb.state + ' · ' + tlMin(pb.position_s) + ' of ' + tlMin(pb.duration_s);
  const items = [...cin.library.movies, ...cin.library.shows.flatMap((s) => s.seasons.flatMap((x) => x.episodes))];
  if (!$('tl_cin_list').contains(document.activeElement)) $('tl_cin_list').replaceChildren(...items.slice(0, 200).map((i) => tlItem(i.kind === 'movie' ? i.title : i.show + ' S' + i.season + 'E' + i.episode + ' ' + i.title, (i.watched ? 'watched' : i.position_s > 10 ? 'resume at ' + tlMin(i.position_s) : 'new'), tlBtn('Play', () => tlPost('/api/cinema/play', { id: i.id }, 'Playing')))));
  $('tl_wiki_list').replaceChildren(...wiki.packs.map((p) => tlItem(p.name, p.size_text + (p.size_exact ? '' : ' (estimate)') + ' · ' + p.state + (p.state === 'downloading' || p.state === 'partial' ? ' ' + Math.round(p.progress * 100) + ' %' : '') + (p.note ? ' · ' + p.note : ''),
    ...(p.format === 'zim' ? [tlBtn('Check size', () => tlPost('/api/wiki/size', { pack: p.id }, (r) => r.size_text ? 'Exactly ' + r.size_text : 'Size unknown')),
      p.state === 'downloading' ? tlBtn('Cancel', () => tlPost('/api/wiki/cancel', { pack: p.id }, 'Cancelling')) : (p.state === 'ready' ? '' : tlBtn(p.state === 'partial' ? 'Resume' : 'Download', () => tlPost('/api/wiki/download', { pack: p.id }, 'Download started')))] : []))));
  const ready = wiki.packs.filter((p) => p.state === 'ready' || p.state === 'system');
  if (idle('tl_wiki_pack')) { const keep = $('tl_wiki_pack').value; $('tl_wiki_pack').replaceChildren(...ready.map((p) => el('option', { value: p.id, textContent: p.name }))); if (keep) $('tl_wiki_pack').value = keep; }
  if (!tlCharsDone) { tlCharsDone = true; $('tl_chars').replaceChildren(...chars.groups.map((g) => el('div', { className: 'chips' }, el('small', { textContent: g.name + ' ' }), ...g.chars.map((c) => el('button', { className: 'chip', type: 'button', textContent: c, onclick: () => tlPost('/api/chars', { char: c }, null) }))))); }
  $('tl_chars_buf').textContent = chars.buffer;
  $('tl_usb_none').hidden = usb.drives.length > 0;
  $('tl_usb_list').replaceChildren(...usb.drives.map((d) => tlItem((d.label || d.device) + ' (' + d.size + ')', d.device + ' · ' + d.mountpoint, tlBtn('Eject', () => act(() => postJson('/api/usb/eject', { device: d.device }), (r) => r.message)))));
  $('tl_hs_state').textContent = !hs.available ? hs.error : (hs.on ? 'On' : 'Off') + ' · ' + hs.ssid + ' · ' + hs.clients + ' devices · ad-block ' + (hs.adblock === null ? '?' : hs.adblock ? 'on' : 'off') + ' · exit node ' + (hs.exit_node === null ? '?' : hs.exit_node ? 'advertised' : 'off');
  $('tl_hs_off').disabled = !hs.on;
  $('tl_net_tiles').replaceChildren(tile('Cable', !net.eth_present ? 'no port' : net.eth_carrier ? net.eth_speed_mbps + ' Mbit/s ' + net.eth_duplex : 'no link'), tile('Address', net.ip || '-'), tile('Gateway', net.gateway || '-'), tile('DNS', net.dns.join(', ') || '-'), tile('Wi-Fi', net.wifi_signal_pct === null ? '-' : net.wifi_ssid + ' ' + net.wifi_signal_pct + ' %'));
  $('tl_net_speedtxt').textContent = net.speed_state === 'running' ? 'Testing…' : net.speed_state === 'done' ? 'Download ' + Math.round(net.speed.down_mbps) + ' Mbit/s' + (net.speed.up_mbps ? ', upload ' + Math.round(net.speed.up_mbps) + ' Mbit/s' : '') + ', ping ' + Math.round(net.speed.latency_ms) + ' ms' + (net.speed.error ? ' (' + net.speed.error + ')' : '') : net.speed.error || '';
  $('tl_net_devs').replaceChildren(...net.devices.map((d) => tlItem(d.ip, d.vendor || d.mac)));
  const r = db.reading;
  $('tl_db_state').textContent = db.on ? (r ? Math.round(r.db_a_slow) + ' ' + db.label + ' · min ' + Math.round(r.min) + ' · max ' + Math.round(r.max) + ' · average ' + Math.round(r.avg) : 'Listening…') : 'Off. ' + db.label + '.';
  $('tl_db_toggle').textContent = db.on ? 'Stop' : 'Start';
  $('tl_mx_none').hidden = mx.streams.length > 0 || !mx.pipewire_available;
  $('tl_mx_note').textContent = [mx.pipewire_available ? '' : 'PipeWire (wpctl, pw-dump) is not available on this machine.', mx.monitor_available ? '' : 'ddcutil is not available: no monitor brightness.', mx.pc_connected ? '' : 'The PC is not connected.'].filter(Boolean).join(' ');
  if (!$('tl_mx_list').contains(document.activeElement)) $('tl_mx_list').replaceChildren(...mx.streams.map((s) => {
    const sl = el('input', { type: 'range', min: 0, max: 100, value: s.volume_pct, ariaLabel: s.name + ' volume' });
    sl.onchange = () => tlPost('/api/mixer/stream', { id: s.id, percent: Number(sl.value) }, null);
    return el('div', { className: 'item' }, el('div', { className: 'main' }, el('b', { textContent: s.name })), sl, tlBtn(s.muted ? 'Unmute' : 'Mute', () => tlPost('/api/mixer/stream', { id: s.id, muted: !s.muted }, null)));
  }));
  $('tl_mx_mon_lbl').textContent = 'HDMI monitor ' + (mx.monitor_brightness === null ? '' : mx.monitor_brightness + ' %');
  if (idle('tl_mx_mon')) $('tl_mx_mon').value = mx.monitor_brightness === null ? 50 : mx.monitor_brightness;
  $('tl_mx_mon').disabled = !mx.monitor_available; $('tl_mx_nl').disabled = !mx.night_light_available;
  if (idle('tl_mx_nl')) $('tl_mx_nl').checked = mx.night_light_on;
  if (idle('tl_mx_pcnl')) $('tl_mx_pcnl').checked = mx.pc_night_light_on;
  $('tl_mx_pcnl').disabled = !mx.pc_connected;
  $('tl_mx_pc').replaceChildren(...mx.pc_outputs.map((o) => {
    const sl = el('input', { type: 'range', min: 0, max: 100, value: o.percent, ariaLabel: 'PC monitor ' + o.name }); sl.disabled = !mx.pc_connected;
    sl.onchange = () => tlPost('/api/mixer/pc/brightness', { output: o.name, percent: Number(sl.value) }, null);
    return el('div', { className: 'item' }, el('div', { className: 'main' }, el('b', { textContent: 'PC monitor ' + o.name })), sl);
  }));
};
setInterval(() => { if (!$('tab-tools').hidden) LOADERS.tools().catch(() => {}); }, 3000);

// ---- School & Learning: school mode, Carry Modes, class recorder, Study Hub
PACK_TABS.push(['school', 'School', 'system']);
const scBtn = (text, fn, quiet = true) => el('button', { className: 'btn' + (quiet ? ' quiet' : ''), type: 'button', textContent: text, onclick: fn });
const scItem = (title, sub, ...buttons) => el('div', { className: 'item' }, el('div', { className: 'main' }, el('b', { textContent: title }), el('small', { textContent: sub })), ...buttons);
const scPost = (path, body, ok) => act(() => postJson(path, body || {}), ok);
const scOnOff = (v) => v ? 'on' : 'off';
// Carry controls: switch id -> [action, CarryView field]
const SC_CARRY = { sc_pretrip: ['pretrip', 'pretrip_charge'], sc_usb: ['usb', 'usb_on'], sc_sun: ['sun_boost', 'sun_boost'], sc_offline: ['offline_first', 'offline_first'],
  sc_sao: ['screen_off_audio', 'screen_off_audio'], sc_hotel: ['hotel_router', 'hotel_router'], sc_priv: ['privacy_lock', 'privacy_lock'], sc_keepwifi: ['keep_wifi', 'keep_wifi'] };
let scNote = null;
let scHubTimer = 0;
// Notes, transcripts and model answers are untrusted: only textContent, never HTML.
function scMarkdown(md) {
  const out = [];
  for (const raw of String(md).split('\n')) {
    const line = raw.trimEnd();
    const h = /^(#{1,4})\s+(.*)$/.exec(line);
    if (h) out.push(el('h3', { textContent: h[2] }));
    else if (/^\s*[-*]\s+/.test(line)) out.push(el('div', { textContent: '• ' + line.replace(/^\s*[-*]\s+/, '') }));
    else if (line.trim()) out.push(el('div', { textContent: line }));
  }
  return out;
}
function scRenderHub(h) {
  $('sc_hub_title').textContent = h.open ? (h.title || '') + (h.subtitle ? ' · ' + h.subtitle : '') : '';
  $('sc_hub_blocks').replaceChildren(...(h.open ? h.blocks : []).map((b) => el('p', { textContent: b.text, title: b.kind })));
  $('sc_hub_chips').replaceChildren(...(h.open ? h.chips : []).map((c) => el('button', { className: 'chip', type: 'button', textContent: c.label, onclick: () => scHubChip(c.id) })));
  $('sc_hub_actions').hidden = !h.open;
  $('sc_hub_in').hidden = $('sc_hub_send').hidden = !(h.open && h.input);
  if (h.open && h.input) $('sc_hub_in').placeholder = h.input_hint || 'Your answer';
}
async function scHubInput() {
  const text = $('sc_hub_in').value.trim();
  if (text && await scPost('/api/study/hub/input', { text })) { $('sc_hub_in').value = ''; setTimeout(() => scHubPoll(), 400); }
}
async function scHubOpen(tool) { if (await scPost('/api/study/hub/open', { tool, arg: '' })) setTimeout(() => scHubPoll(), 400); }
async function scHubPoll(tries = 40) {
  clearTimeout(scHubTimer);
  let h;
  try { h = await api('/api/study/hub'); } catch (e) { return; }
  scRenderHub(h);
  if (h.busy && tries > 0) scHubTimer = setTimeout(() => scHubPoll(tries - 1), 1000);
}
async function scHubChip(id) { if (await scPost('/api/study/hub/chip', { id })) { setTimeout(() => scHubPoll(), 400); } }
async function scAsk() {
  const text = $('sc_ask').value.trim();
  if (!text) return;
  if (await scPost('/api/study/ask', { text })) { $('sc_ask').value = ''; $('sc_hub_title').textContent = 'Thinking…'; setTimeout(() => scHubPoll(), 500); }
}
async function scOpenNote(path) {
  let d;
  try { d = await api('/api/study/note?path=' + encodeURIComponent(path)); } catch (e) { return toast(e.message, true); }
  scNote = path;
  $('sc_note_title').textContent = path;
  $('sc_note_body').replaceChildren(...scMarkdown(d.markdown));
  $('sc_note_view').hidden = false;
}
async function scSearch() {
  const q = $('sc_q').value.trim();
  if (!q) return;
  let r;
  try { r = await api('/api/study/search?q=' + encodeURIComponent(q)); } catch (e) { return toast(e.message, true); }
  $('sc_q_none').hidden = r.hits.length > 0;
  $('sc_q_hits').replaceChildren(...r.hits.map((h) => scItem(h.note.subject + ' · ' + h.note.topic, h.snippet, scBtn('Open', () => scOpenNote(h.note.path)))));
}
function scWire() {
  if (scWire.done) return; scWire.done = true;
  const sw = (id, fn) => $(id).addEventListener('change', async () => { if (!await fn($(id).checked)) $(id).checked = !$(id).checked; });
  sw('sc_mode', (on) => save('/api/school/mode', { on }, on ? 'School mode on' : 'School mode off'));
  sw('sc_sound', (on) => save('/api/school/sound', { on }, on ? 'Sound allowed at school' : 'Muted at school'));
  sw('sc_carry_school', (on) => save('/api/carry/mode', { mode: on ? 'school' : 'off' }, on ? 'School Carry Mode on' : 'Carry mode off'));
  sw('sc_carry_carry', (on) => save('/api/carry/mode', { mode: on ? 'carry' : 'off' }, on ? 'Carry Mode on' : 'Carry mode off'));
  for (const [id, [action]] of Object.entries(SC_CARRY)) sw(id, (on) => save('/api/carry/action', { action, value: scOnOff(on) }));
  $('sc_rec').onclick = () => scPost('/api/lecture/toggle', { subject: $('sc_subject').value.trim() });
  $('sc_confused').onclick = () => scPost('/api/lecture/confused', {}, 'Marked');
  $('sc_note_close').onclick = () => { scNote = null; $('sc_note_view').hidden = true; };
  $('sc_ask_go').onclick = scAsk;
  $('sc_ask').onkeydown = (e) => { if (e.key === 'Enter') scAsk(); };
  $('sc_hub_close').onclick = async () => { if (await scPost('/api/study/hub/close', {})) setTimeout(() => scHubPoll(0), 300); };
  $('sc_hub_send').onclick = scHubInput;
  $('sc_hub_in').onkeydown = (e) => { if (e.key === 'Enter') scHubInput(); };
  $('sc_q_go').onclick = scSearch;
  $('sc_q').onkeydown = (e) => { if (e.key === 'Enter') scSearch(); };
}
function scPlanText(p) {
  const bits = ['CPU ' + p.cpu.toLowerCase() + ' on ' + p.cores + ' cores', p.refresh_hz + ' Hz screen'];
  bits.push(p.brightness ? 'brightness ' + p.brightness[0] + '–' + p.brightness[1] + '%' : 'brightness as set');
  bits.push('camera ' + p.camera.toLowerCase(), 'Wi-Fi ' + p.wifi.toLowerCase(), 'USB ' + (p.usb_power ? 'powered' : 'off'));
  if (p.frozen) bits.push('background jobs paused');
  return bits.join(' · ');
}
LOADERS.school = async () => {
  scWire();
  const s = await api('/api/school');
  const sc = s.school, c = s.carry, l = s.lecture;
  if (idle('sc_mode')) $('sc_mode').checked = sc.school_mode;
  if (idle('sc_sound')) $('sc_sound').checked = sc.allow_sound;
  $('sc_mode_note').textContent = sc.school_mode ? (sc.scheduled && !sc.manual ? 'On by the schedule' : 'On') : 'Off';
  $('sc_muted').textContent = sc.audio_muted ? 'Muted now' : 'Sound is allowed now';
  if (idle('sc_carry_school')) $('sc_carry_school').checked = c.mode === 'school';
  if (idle('sc_carry_carry')) $('sc_carry_carry').checked = c.mode === 'carry';
  const live = c.mode === 'school' || c.mode === 'carry';
  $('sc_carry_live').hidden = !live;
  if (live) {
    $('sc_tiles').replaceChildren(tile('Battery', Math.round(c.battery_pct) + '%'), tile(c.on_battery ? 'Time left' : 'Power', c.on_battery ? (c.runtime_label || '–') : 'Plugged in'),
      tile('Draw', c.draw_w.toFixed(1) + ' W'), tile('Temperature', Math.round(c.temp_c) + ' °C' + (c.thermal_warn ? ' (hot)' : '')),
      tile('Power bank', c.usb_on ? c.usb_watts.toFixed(1) + ' W' : 'Off'));
    for (const [id, [, field]] of Object.entries(SC_CARRY)) if (idle(id)) $(id).checked = !!c[field];
    $('sc_pretrip_note').textContent = 'Charges to ' + c.charge_limit_pct + '%';
    $('sc_usb_note').textContent = c.usb_cut ? 'Cut: battery is low' : (c.usb_on ? 'Phone charging' : '');
    $('sc_hotel_note').textContent = c.hotel_router ? 'Sharing' + (c.tethered ? ' · phone tethered' : '') : (c.captive_url ? 'Sign-in page found' : '');
    $('sc_carry_note').textContent = c.note || '';
  }
  const p = s.power;
  $('sc_plan_none').hidden = !!p; $('sc_plan').textContent = p ? scPlanText(p) : '';
  $('sc_rec').textContent = l.recording ? 'Stop recording' : 'Start recording';
  $('sc_rec').classList.toggle('primary', !l.recording);
  $('sc_confused').disabled = !l.recording;
  if (idle('sc_subject') && l.recording) $('sc_subject').value = l.subject;
  const min = Math.floor(l.elapsed_s / 60), sec = String(l.elapsed_s % 60).padStart(2, '0');
  $('sc_rec_state').textContent = l.recording ? 'Recording ' + l.subject + ' · ' + min + ':' + sec + ' · ' + l.markers + ' marked'
    : l.processing ? 'Writing the note… ' + l.chunks_done + ' of ' + l.chunks_total : 'Not recording.';
  let st;
  try { st = await api('/api/study'); } catch (e) { return; } // locked or no notes
  const o = st.overview;
  $('sc_tiles_hub').replaceChildren(...st.tiles.map((t) => el('button', { className: 'chip', type: 'button', textContent: t.label, title: t.hint, onclick: () => scHubOpen(t.id) })));
  $('sc_bundles_none').hidden = o.bundles.length > 0;
  $('sc_bundles').replaceChildren(...o.bundles.map((b) => scItem(b.title + ' · ' + b.subject, b.date + ' · ' + b.days_left + ' days · ' + b.lectures + ' lectures' + (b.label ? ' · ' + b.label : ''))));
  $('sc_props_none').hidden = o.proposals.length > 0;
  $('sc_props').replaceChildren(...o.proposals.map((q) => scItem(q.title, q.kind + ' · ' + q.date + (q.subject ? ' · ' + q.subject : ''),
    scBtn('Add', () => scPost('/api/lecture/calendar', { id: q.id, add: true }, 'Added to the calendar'), false), scBtn('Dismiss', () => scPost('/api/lecture/calendar', { id: q.id, add: false }, 'Dismissed')))));
  $('sc_notes_none').hidden = o.notes.length > 0;
  $('sc_notes').replaceChildren(...o.notes.map((n) => scItem(n.subject + ' · ' + n.topic, n.date + (n.exam_hints ? ' · ' + n.exam_hints + ' exam hints' : ''), scBtn('Open', () => scOpenNote(n.path)))));
};
setInterval(() => { if (!$('tab-school').hidden && $('sc_rec_state').textContent.startsWith('Recording')) LOADERS.school().catch(() => {}); }, 1000);

// The tab bar scrolls sideways (25+ tabs, no scrollbar): keep the selected tab in view, also when a
// tab is opened from a link or #hash.
{
  const baseShowTab = showTab;
  showTab = function (name) {
    baseShowTab(name);
    const b = document.querySelector('nav button[aria-selected="true"]');
    if (b) b.scrollIntoView({ inline: 'center', block: 'nearest' });
  };
}
