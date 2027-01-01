/* ---------- Computers that can be turned on from here ---------- */

/** Each line has the MAC address, the IP address or `-`, and the name. What is not understood stays as it is. */
const COMPUTERS = '/computers.txt';
const COMPUTERS_START = '# MAC address, IP address (or -) and name of the computers that "Wake" can turn on\n';

/** As any system writes it. Returns nothing if it is not the one of a device. */
function readMac(text) {
  const digits = text.trim().toLowerCase().replace(/[-:. ]/g, '');
  if (!/^[0-9a-f]{12}$/.test(digits) || /^0+$/.test(digits) || parseInt(digits.slice(0, 2), 16) & 1) return null;
  return digits.match(/../g).join(':');
}
const isAddress = (text) => /^\d+(\.\d+){3}$/.test(text) && text.split('.').every((part) => part.length < 4 && Number(part) < 256);
function readComputer(line) {
  const [, text, address, name] = line.match(/^\s*([^\s#]+)\s+(\S+)\s+(\S.*?)\s*$/) ?? [];
  const mac = text && readMac(text);
  return mac && (address === '-' || isAddress(address)) ? { line, mac, address: address === '-' ? '' : address, name } : null;
}
async function readComputers() {
  const isThere = (await board.json('files', '/')).some(({ name }) => name.toLowerCase() === COMPUTERS.slice(1));
  return isThere ? new TextDecoder().decode(await readFile(COMPUTERS)) : COMPUTERS_START;
}
const listComputers = async () => (await readComputers()).split(/\r?\n/).map(readComputer).filter(Boolean);
const computerNames = async () => (await listComputers()).map(({ name }) => name);
const isSameName = (one, other) => one.toLowerCase() === other.toLowerCase();
/** The jobs of “Schedule” call the computers by their name. */
async function renameInJobs(name, newName) {
  const { text, jobs } = await board.json('cron');
  const lines = text.split('\n');
  const own = jobs.filter((job) => job.action === 'wake' && isSameName(job.arguments, name));
  for (const { number, arguments: old } of own) lines[number - 1] = `${lines[number - 1].slice(0, lines[number - 1].lastIndexOf(old))}${newName}`;
  if (own.length) await board.ask('save-cron', [], utf8(lines.join('\n')));
}

function wakeTool(view) {
  /** How long a computer can take to start. */
  const START_MS = 180_000;
  const list = h('div', {});
  const add = button('Add', 'plus', () => edit(), 'primary');
  view.actions.append(add);
  view.main.append(card('Computers', null, list),
    h('p', { class: 'muted small' }, 'The computer has to allow it: in its BIOS or UEFI and, in Windows, also in the properties of its network card. It usually works only with a cable, and on the same network as the board.'));
  let computers = null;
  /** By address: whether it answers to pings, and until when it can be starting. */
  const answers = new Map(), starting = new Map();

  const refresh = async () => {
    computers = await listComputers();
    if (!view.isOver) draw();
  };
  /** Changes a line, adds it if there is no old one, or removes it if there is no new one. */
  const change = async (old, line) => {
    const lines = (await readComputers()).trimEnd().split(/\r?\n/);
    const place = old ? lines.indexOf(old.line) : lines.length;
    if (place < 0) throw new Error('Somebody else has changed it in the meantime.');
    lines.splice(place, 1, ...(line ? [line] : []));
    await writeFile(COMPUTERS, utf8(`${lines.join('\n')}\n`));
    await refresh();
  };

  const edit = async (old) => {
    const [scan, neighbors] = await Promise.all([board.json('net-devices'), board.json('net-neighbors')]);
    const known = new Map([...neighbors, ...(scan?.devices ?? [])].filter(({ address }) => address !== status?.network?.address).map((device) => [device.mac, device]));
    const field = (text, input, hint) => h('label', { class: 'field' }, text, input, hint && h('span', { class: 'hint muted small' }, hint));
    const text = (value, placeholder, isNeeded) => h('input', { value, placeholder, required: isNeeded, maxlength: 60, autocomplete: 'off', spellcheck: 'false' });
    const name = text(old?.name ?? '', 'Office', true), mac = text(old?.mac ?? '', 'a8:a1:59:00:00:00', true), address = text(old?.address ?? '', '192.168.1.20', false);
    const device = h('select', { onchange() {
      const chosen = known.get(device.value);
      if (!chosen) return;
      [mac.value, address.value] = [chosen.mac, chosen.address];
      name.value ||= knownNames.get(chosen.address) ?? '';
    } }, h('option', { value: '' }, 'Written by hand'), [...known.values()].map((one) => h('option', { value: one.mac }, [one.address, knownNames.get(one.address), one.mac].filter(Boolean).join(' · '))));
    const isDone = await dialog({
      title: old ? 'Edit the computer' : 'Add a computer', accept: old ? 'Save' : 'Add',
      content: [!old && field('Device', device, 'Those that are on now. If it is not there, press “Scan” in “Devices”.'), field('Name', name), field('MAC address', mac, 'The one of its cable, not the one of its Wi-Fi.'),
        field('IP address, if you want to see whether it is on', address)].filter(Boolean),
      onsubmit: async () => {
        const [first, second, third] = [readMac(mac.value), address.value.trim(), name.value.trim()];
        if (!third) throw new Error('The name is missing.');
        if (!first) throw new Error('The MAC address is not valid: it has 12 digits, from 0 to 9 and from a to f.');
        if (second && !isAddress(second)) throw new Error('The IP address is not valid.');
        if (computers?.some((other) => other.mac === first && other.line !== old?.line)) throw new Error('There is already one with this MAC address.');
        if (computers?.some((other) => isSameName(other.name, third) && other.line !== old?.line)) throw new Error('There is already one with this name.');
        await change(old, `${first}  ${second || '-'}  ${third}`);
        if (old && old.name !== third) await renameInJobs(old.name, third);
      },
    });
    if (isDone) toast(old ? 'Computer saved' : 'Computer added');
  };

  const wake = ({ name, mac, address }) => attempt(async () => {
    await board.json('net-wake', mac);
    if (address && !answers.get(address)) starting.set(address, Date.now() + START_MS);
    draw();
  }, `Signal sent to ${name}`);
  const stateOf = (address) => {
    if (!address) return h('span', { class: 'muted' }, '—');
    if (answers.get(address)) return badge('on', 'good');
    if (starting.get(address) > Date.now()) return badge('starting…', 'warn');
    return answers.has(address) ? badge('no answer') : h('span', { class: 'spinner' });
  };
  const draw = () => list.replaceChildren(computers.length ? table(['Computer', ['State', 'wide-only'], ''], computers.map((computer) => h('tr', {},
    h('td', {}, h('div', { class: 'name' }, computer.name), h('div', { class: 'row links small muted mono' }, computer.address && h('span', {}, computer.address), h('span', { class: 'nowrap' }, computer.mac)),
      h('div', { class: 'narrow-only' }, stateOf(computer.address))),
    h('td', { class: 'wide-only' }, stateOf(computer.address)),
    h('td', {}, h('div', { class: 'row end' }, button('Wake', 'power', () => wake(computer)), iconButton('Edit', 'edit', () => attempt(() => edit(computer))),
      iconButton('Remove', 'trash', async () => {
        if (await ask(`Remove ${computer.name}?`, 'It is only removed from this list.', 'Remove', 'danger')) attempt(() => change(computer), 'Computer removed');
      }, 'danger'))))))
    : empty('There are no computers yet. Press “Add” while the one that you want is on: then the board can find its addresses.'));

  view.load(refresh);
  view.every(4000, async () => {
    for (const { address } of computers ?? []) {
      if (!address) continue;
      const { outcome } = await sendPing(address, 64, 56).catch(() => ({}));
      if (view.isOver) return;
      answers.set(address, outcome === 'reply');
      if (outcome === 'reply') starting.delete(address);
      draw();
    }
  });
}
