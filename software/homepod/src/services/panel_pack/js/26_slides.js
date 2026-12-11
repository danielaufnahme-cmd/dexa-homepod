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

