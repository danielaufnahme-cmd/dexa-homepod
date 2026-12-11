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
    const time = String(al.hour).padStart(2, '0') + ':' + String(al.minute).padStart(2, '0');
    return el('div', { className: 'item' },
      el('span', {}, el('b', { textContent: time }), el('small', { textContent: ' ' + (al.label || 'Alarm') + (al.repeat_daily ? ' · daily' : '') })));
  }));
}
LOADERS.clock = async () => { await loadPrefs(); await Promise.all([loadFrame(), loadAlarms()]); };

