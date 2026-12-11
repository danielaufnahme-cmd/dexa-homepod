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

