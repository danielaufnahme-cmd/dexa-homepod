// ---- Hardware: diagnostics and LED colours
const diagSay = (text) => { $('diag_result').textContent = text; };
$('diag_sweep').addEventListener('click', () => act(() => api('/api/diag/speaker-sweep', { method: 'POST' }), 'Playing a 3 second sweep'));
$('diag_led').addEventListener('click', () => act(() => api('/api/diag/led-test', { method: 'POST' }), 'LEDs: red, green, blue, white'));
$('diag_cam').addEventListener('click', async () => {
  const r = await act(() => api('/api/diag/camera-test', { method: 'POST' }));
  if (r) diagSay('Camera frame: ' + r.width + ' x ' + r.height + ', ' + Math.round(r.bytes / 1024) + ' kB in ' + r.ms + ' ms');
});
let touchOn = false;
$('diag_touch').addEventListener('click', () => act(() => postJson('/api/diag/touch-test', { on: !touchOn }), touchOn ? 'Touch test ended' : 'Tap the targets on the Dexa HomePod'));
const LED_KEYS = ['listening', 'thinking', 'speaking', 'music'];
for (const k of LED_KEYS) $('led_' + k).addEventListener('change', () => save('/api/leds', { [k]: $('led_' + k).value }));
$('led_music_glow').addEventListener('change', () => save('/api/leds', { music_glow: $('led_music_glow').checked }));
const num = (v, digits, unit) => v == null ? 'n/a' : v.toFixed(digits) + unit;
LOADERS.diag = async () => {
  const [d, l] = await Promise.all([api('/api/diag/status'), api('/api/leds')]);
  const th = d.cpu.throttle;
  $('diag_tiles').replaceChildren(
    tile('Microphone', num(d.mic_db, 0, ' dB')),
    tile('Camera', d.camera.running ? num(d.camera.fps, 1, ' fps') : 'off'),
    tile('Battery', d.power.available ? num(d.power.voltage, 2, ' V') + ' · ' + num(d.power.current_a, 2, ' A') : 'no sensor'),
    tile('CPU', num(d.cpu.temp_c, 1, ' °C')),
    tile('Load', num(d.cpu.load_1m, 2, '')),
    tile('Throttling', !th ? 'n/a' : th.under_voltage ? 'Under-voltage' : th.throttled ? 'Throttled' : th.happened_since_boot ? 'Earlier (' + th.raw + ')' : 'None'),
    tile('LEDs', l.available ? d.leds.mode : 'not found'));
  // -60 dB .. 0 dB across the bar.
  $('diag_mic').style.setProperty('--p', d.mic_db == null ? 0 : Math.max(0, Math.min(1, (d.mic_db + 60) / 60)));
  $('diag_buttons').replaceChildren(
    ...d.buttons.gpio.map((b) => el('div', { className: 'item' }, el('span', {}, el('b', { textContent: b.name }), el('small', { textContent: ' GPIO ' + b.pin })),
      el('span', { textContent: b.level == null ? 'not available' : (b.level === (d.buttons.active_low ? 0 : 1) ? 'pressed' : 'released') }))),
    ...d.buttons.presses.map((p) => el('div', { className: 'item' }, el('span', { textContent: p.time + ' ' + p.button }), el('small', { textContent: p.press }))));
  touchOn = d.touch.active;
  $('diag_touch').textContent = touchOn ? 'End touch test' : 'Touch test';
  if (touchOn || d.touch.taps.length) $('diag_touch_state').textContent = d.touch.taps.length + ' taps: ' + d.touch.taps.map((t) => Math.round(t[0]) + ',' + Math.round(t[1])).join('  ');
  for (const k of LED_KEYS) if (idle('led_' + k)) $('led_' + k).value = l.colors[k];
  if (idle('led_music_glow')) $('led_music_glow').checked = l.colors.music_glow;
};

