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

