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

