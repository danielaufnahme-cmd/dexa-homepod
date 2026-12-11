// ---- Voice: intercom, notes, routines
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
  const [n, r] = await Promise.all([api('/api/notes'), api('/api/routines')]);
  const nk = JSON.stringify(n.notes);
  if (nk !== noteKey) {
    noteKey = nk;
    $('note_list').replaceChildren(...n.notes.map((note) => {
      const q = encodeURIComponent(note.file);
      return el('div', { className: 'item' },
        el('span', {}, el('b', { textContent: note.title }), el('small', { textContent: ' ' + note.file.slice(5, 13) })),
        el('span', { className: 'actions' },
          el('button', { className: 'btn quiet', textContent: 'Open', type: 'button', onclick: () => openNote(note.file) }),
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

