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
  await act(() => postJson('/api/scans', {}), (r) => 'Scan saved: ' + r.title);
  $('scan_btn').disabled = false;
});
const saveFirstSight = () => save('/api/briefing/first-sight', { enabled: $('fs_enabled').checked, window_start: $('fs_start').value, window_end: $('fs_end').value });
for (const id of ['fs_enabled', 'fs_start', 'fs_end']) $(id).addEventListener('change', saveFirstSight);
LOADERS.camera = async () => {
  await loadPrefs();
  const c = await api('/api/camera/state');
  if (idle('mirror_on')) $('mirror_on').checked = c.mirror;
  $('cam_none').hidden = c.camera || !$('cam_stream').hidden;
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
      el('button', { className: 'btn quiet', textContent: 'Remove', type: 'button', onclick: () => act(() => del('/api/scans?id=' + s.id), 'Scan removed') })))));
};

