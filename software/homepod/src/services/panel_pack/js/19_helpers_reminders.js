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

