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


