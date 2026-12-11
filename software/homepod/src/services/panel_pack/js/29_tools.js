// ---- Tools tab (services/web_tools.rs)
PACK_TABS.push(['tools', 'Tools', 'system']);
const tlPost = (path, body, ok) => act(() => postJson(path, body), ok);
const tlBtn = (text, fn) => el('button', { className: 'btn quiet', type: 'button', textContent: text, onclick: fn });
const tlItem = (title, sub, ...buttons) => el('div', { className: 'item' }, el('div', { className: 'main' }, el('b', { textContent: title }), el('small', { textContent: sub })), ...buttons);
const tlMin = (s) => Math.floor(s / 60) + ' min';
// Add (id 0) or edit one saved quick command of SSH server `id`: name, then the one-line command.
async function tlCmdEdit(id, c) {
  const name = prompt('Command name', c.name); if (name === null || !name.trim()) return;
  const command = prompt('Command (one line, runs on the server)', c.command); if (command === null || !command.trim()) return;
  await tlPost('/api/tunnels/commands', { id, command: { id: c.id, name: name.trim(), command: command.trim() } }, 'Saved');
}
function tlWire() {
  if (tlWire.done) return; tlWire.done = true;
  $('tl_tun_add').onclick = async () => {
    const kind = $('tl_tun_kind').value;
    const spec = { name: $('tl_tun_name').value, host: $('tl_tun_host').value, user: $('tl_tun_user').value, port: Number($('tl_tun_port').value) || 22, expose: $('tl_tun_expose').checked,
      key_path: $('tl_tun_key').value.trim(),
      forwards: $('tl_tun_bind').value.trim() || $('tl_tun_target').value.trim() ? [{ kind, bind: $('tl_tun_bind').value, target: kind === 'dynamic' ? '' : $('tl_tun_target').value }] : [] };
    await tlPost('/api/tunnels', spec, 'Saved');
  };
  $('tl_cin_scan').onclick = () => tlPost('/api/cinema/scan', {}, 'Scanning');
  $('tl_cin_pause').onclick = () => tlPost('/api/cinema/ctl', { action: 'toggle' }, null);
  $('tl_cin_back').onclick = () => tlPost('/api/cinema/ctl', { action: 'seek', value: -30 }, null);
  $('tl_cin_fwd').onclick = () => tlPost('/api/cinema/ctl', { action: 'seek', value: 30 }, null);
  $('tl_cin_next').onclick = () => tlPost('/api/cinema/ctl', { action: 'next' }, null);
  $('tl_cin_stop').onclick = () => tlPost('/api/cinema/ctl', { action: 'stop' }, null);
  $('tl_hs_off').onclick = () => confirm('Switch the hotspot off? Devices connected to it lose their Wi-Fi.') && tlPost('/api/hotspot/off', {}, 'Switching off');
  $('tl_mx_mon').onchange = () => tlPost('/api/mixer/monitor', { percent: Number($('tl_mx_mon').value) }, null);
  $('tl_mx_nl').onchange = () => tlPost('/api/mixer/nightlight', { on: $('tl_mx_nl').checked, temperature: 4500 }, null);
  $('tl_mx_pcnl').onchange = () => tlPost('/api/mixer/pc/nightlight', { on: $('tl_mx_pcnl').checked, temperature: 4500 }, null);
}
LOADERS.tools = async () => {
  tlWire();
  const [tun, cin, usb, hs, mx] = await Promise.all(['tunnels', 'cinema', 'usb', 'hotspot', 'mixer'].map((p) => api('/api/' + p)));
  $('tl_tun_none').hidden = tun.tunnels.length > 0;
  $('tl_tun_list').replaceChildren(...tun.tunnels.flatMap((t) => [tlItem(t.spec.name + (t.running ? ' (running)' : ''), t.spec.user + '@' + t.spec.host + ':' + t.spec.port + ' · ' + t.spec.forwards.map((f) => f.kind + ' ' + f.bind + (f.target ? ' > ' + f.target : '')).join(', ') + (t.last_error ? ' · ' + t.last_error : ''),
    ...(t.spec.forwards.length === 0 ? [] : [t.running ? tlBtn('Stop', () => tlPost('/api/tunnels/stop', { id: t.spec.id }, 'Stopping')) : tlBtn('Start forwards', () => tlPost('/api/tunnels/start', { id: t.spec.id }, 'Starting'))]),
    tlBtn('Add command', () => tlCmdEdit(t.spec.id, { id: 0, name: '', command: '' })),
    tlBtn('Delete', () => confirm('Delete server ' + t.spec.name + '?') && act(() => del('/api/tunnels?id=' + t.spec.id), 'Deleted'))),
    // Its saved quick commands (they run from the HomePod screen: SSH, a server, the lightning button).
    ...(t.spec.commands || []).map((c) => tlItem('↳ ' + c.name, c.command,
      tlBtn('Edit', () => tlCmdEdit(t.spec.id, c)),
      tlBtn('Delete', () => confirm('Delete command ' + c.name + '?') && act(() => del('/api/tunnels/commands?id=' + t.spec.id + '&cmd=' + c.id), 'Deleted'))))]));
  const pb = cin.playback;
  $('tl_cin_state').textContent = !cin.library.available ? 'mpv is not available on this machine.' : pb.state === 'stopped' ? 'Nothing is playing.' : (pb.item ? pb.item.title : '') + ' · ' + pb.state + ' · ' + tlMin(pb.position_s) + ' of ' + tlMin(pb.duration_s);
  const items = [...cin.library.movies, ...cin.library.shows.flatMap((s) => s.seasons.flatMap((x) => x.episodes))];
  if (!$('tl_cin_list').contains(document.activeElement)) $('tl_cin_list').replaceChildren(...items.slice(0, 200).map((i) => tlItem(i.kind === 'movie' ? i.title : i.show + ' S' + i.season + 'E' + i.episode + ' ' + i.title, (i.watched ? 'watched' : i.position_s > 10 ? 'resume at ' + tlMin(i.position_s) : 'new'), tlBtn('Play', () => tlPost('/api/cinema/play', { id: i.id }, 'Playing')))));
  $('tl_usb_none').hidden = usb.drives.length > 0;
  $('tl_usb_list').replaceChildren(...usb.drives.map((d) => tlItem((d.label || d.device) + ' (' + d.size + ')', d.device + ' · ' + d.mountpoint, tlBtn('Eject', () => act(() => postJson('/api/usb/eject', { device: d.device }), (r) => r.message)))));
  $('tl_hs_state').textContent = !hs.available ? hs.error : (hs.on ? 'On' : 'Off') + ' · ' + hs.ssid + ' · ' + hs.clients + ' devices · ad-block ' + (hs.adblock === null ? '?' : hs.adblock ? 'on' : 'off') + ' · exit node ' + (hs.exit_node === null ? '?' : hs.exit_node ? 'advertised' : 'off');
  $('tl_hs_off').disabled = !hs.on;
  $('tl_mx_none').hidden = mx.streams.length > 0 || !mx.pipewire_available;
  $('tl_mx_note').textContent = [mx.pipewire_available ? '' : 'PipeWire (wpctl, pw-dump) is not available on this machine.', mx.monitor_available ? '' : 'ddcutil is not available: no monitor brightness.', mx.pc_connected ? '' : 'The PC is not connected.'].filter(Boolean).join(' ');
  if (!$('tl_mx_list').contains(document.activeElement)) $('tl_mx_list').replaceChildren(...mx.streams.map((s) => {
    const sl = el('input', { type: 'range', min: 0, max: 100, value: s.volume_pct, ariaLabel: s.name + ' volume' });
    sl.onchange = () => tlPost('/api/mixer/stream', { id: s.id, percent: Number(sl.value) }, null);
    return el('div', { className: 'item' }, el('div', { className: 'main' }, el('b', { textContent: s.name })), sl, tlBtn(s.muted ? 'Unmute' : 'Mute', () => tlPost('/api/mixer/stream', { id: s.id, muted: !s.muted }, null)));
  }));
  $('tl_mx_mon_lbl').textContent = 'HDMI monitor ' + (mx.monitor_brightness === null ? '' : mx.monitor_brightness + ' %');
  if (idle('tl_mx_mon')) $('tl_mx_mon').value = mx.monitor_brightness === null ? 50 : mx.monitor_brightness;
  $('tl_mx_mon').disabled = !mx.monitor_available; $('tl_mx_nl').disabled = !mx.night_light_available;
  if (idle('tl_mx_nl')) $('tl_mx_nl').checked = mx.night_light_on;
  if (idle('tl_mx_pcnl')) $('tl_mx_pcnl').checked = mx.pc_night_light_on;
  $('tl_mx_pcnl').disabled = !mx.pc_connected;
  $('tl_mx_pc').replaceChildren(...mx.pc_outputs.map((o) => {
    const sl = el('input', { type: 'range', min: 0, max: 100, value: o.percent, ariaLabel: 'PC monitor ' + o.name }); sl.disabled = !mx.pc_connected;
    sl.onchange = () => tlPost('/api/mixer/pc/brightness', { output: o.name, percent: Number(sl.value) }, null);
    return el('div', { className: 'item' }, el('div', { className: 'main' }, el('b', { textContent: 'PC monitor ' + o.name })), sl);
  }));
};
setInterval(() => { if (!$('tab-tools').hidden) LOADERS.tools().catch(() => {}); }, 3000);

