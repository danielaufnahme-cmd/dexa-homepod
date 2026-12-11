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

