/* ---------- The settings file ---------- */

// As in src/settings/lines.rs.
const isComment = (line) => line.trimStart().startsWith('#');
function getSetting(text, name) {
  for (const line of text.replace(/^\uFEFF/, '').split(/\r?\n/)) {
    const equals = line.indexOf('=');
    if (!isComment(line) && equals >= 0 && line.slice(0, equals).trim() === name) return line.slice(equals + 1).trim();
  }
  return null;
}
/** Without a value, the line is left as a comment. */
function setSetting(text, name, value) {
  if ((getSetting(text, name) ?? null) === value) return text;
  const lines = text.split('\n');
  const isLine = (line) => line.split('=')[0].trim() === name && line.includes('=');
  let index = lines.findIndex((line) => !isComment(line) && isLine(line));
  if (index < 0 && value !== null) index = lines.findIndex((line) => isComment(line) && isLine(line.trimStart().slice(1)));
  const line = value === null ? `#${name}=` : `${name}=${value}`;
  if (index >= 0) lines[index] = line;
  else if (value !== null) {
    while (lines.length && !lines.at(-1).trim()) lines.pop();
    lines.push(line, '');
  }
  return lines.join('\n');
}

async function saveSettings(old, text) {
  // Opened by name, a new address does not matter, and the other way round.
  const isByName = location.hostname.endsWith('.local');
  const names = ['admin.port', isByName ? 'net.hostname' : 'net.address'];
  const moves = names.some((name) => (getSetting(old, name) || '') !== (getSetting(text, name) || ''));
  const isRisky = SETTINGS.flatMap(({ fields }) => fields).some(({ name }) => !name.startsWith('programs.') && getSetting(old, name) !== getSetting(text, name));
  if (isRisky && !await ask('Try out the new settings?', 'The board restarts with them. If this page can sign in again, they are kept. Otherwise, the board goes back to the previous ones by itself after 3 minutes.', 'Restart and try')) return false;
  const answer = JSON.parse(decoder.decode(await board.ask('save-settings', [], utf8(text))));
  if (answer.result === 'same') return toast('There is nothing to change'), true;
  if (answer.result === 'saved') return toast('Settings saved'), true;
  if (moves) {
    const address = isByName
      ? `${(getSetting(text, 'net.hostname') || 'zeroos').replace(/\.local$/, '')}.local`
      : (getSetting(text, 'net.address') || '').split('/')[0] || location.hostname;
    const url = `http://${address}:${getSetting(text, 'admin.port') || 88}/`;
    board.isLeaving = true;
    showCover('This page moves', 'The board is restarting at another address. Sign in there within 3 minutes and press “Keep”; otherwise, it goes back to this one.', true, h('a', { href: url }, url));
    return false;
  }
  await waitForTrial('settings', { user: getSetting(text, 'admin.user'), password: getSetting(text, 'admin.password') });
  toast('The new settings work, and are now the usual ones');
  return true;
}

const SETTINGS = [
  { title: 'Wi-Fi', fields: [
    { name: 'wifi.ssid', label: 'Network name' },
    { name: 'wifi.password', label: 'Password', isSecret: true, hint: 'From 8 to 63 characters. WPA2.' },
    { name: 'wifi.ssid2', label: 'Second network', hint: 'Optional: for when the first one fails. There, the router gives the address.' },
    { name: 'wifi.password2', label: 'Password of the second one', isSecret: true },
    { name: 'wifi.country', label: 'Country', hint: 'Two letters, such as ES.' },
  ] },
  { title: 'Network', note: 'Without a fixed address, the router gives one.', fields: [
    { name: 'net.hostname', label: 'Name of the board', hint: 'Without it, zeroos: this page is then at zeroos.local.' },
    { name: 'net.address', label: 'Fixed address', hint: 'Such as 192.168.1.50/24.' },
    { name: 'net.gateway', label: 'Gateway', hint: 'Normally, the router.' },
    { name: 'net.dns', label: 'Name server (DNS)', hint: 'Without it, the gateway.' },
  ] },
  { title: 'Time', fields: [
    { name: 'time.zone', label: 'Time zone', hint: 'Such as Europe/Madrid.' },
    { name: 'time.ntp', label: 'Time server', hint: 'Without it, pool.ntp.org.' },
  ] },
  { title: 'Programs', fields: [
    { name: 'programs.startup', label: 'Start with the board', canBeEmpty: true, hint: 'Names separated by commas, in the order in which they start. Empty: none. It is also in Programs.' },
    { name: 'programs.network', label: 'Wait for the network', hint: 'Those of them that start when the board has an address. Names separated by commas.' },
    { name: 'programs.time', label: 'Wait for the time', hint: 'Those of them that start when the board knows the date and time. Names separated by commas.' },
    { name: 'programs.delay', label: 'Delays', hint: 'Seconds that some of them wait after the previous one, such as web:5,client:30.' },
    { name: 'programs.no-network', label: 'Without network', hint: 'Those that cannot use the network. Names separated by commas. It is also in Programs.' },
    { name: 'programs.no-pins', label: 'Without pins', hint: 'Those that cannot use the pins, nor what is connected to them. Names separated by commas.' },
    { name: 'programs.no-files', label: 'Without the files of others', hint: 'Those that can only use their own files, and cannot start other programs. Names separated by commas.' },
  ] },
  { title: 'Administration', note: 'This page.', fields: [
    { name: 'admin.user', label: 'User' },
    { name: 'admin.password', label: 'Password', isSecret: true, hint: 'From 8 to 64 characters.' },
    { name: 'admin.port', label: 'Port', hint: 'Without it, 88.' },
  ] },
  { title: 'Serial port', note: 'The messages for a terminal connected to the board.', fields: [
    { name: 'serial.colors', label: 'Colours', hint: 'yes or no. Without it, no: not all the terminals show them.' },
  ] },
  { title: 'Updates from the computer', fields: [
    { name: 'update.key', label: 'Key', isSecret: true, hint: 'The one of “make key”. Without it, “make update” does not work.' },
  ] },
];
