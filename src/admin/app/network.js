/* ---------- Network ---------- */

/** Each one has its own address, such as `#network/ping/192.168.1.1`. */
const NETWORK_TOOLS = {
  check: ['Diagnosis', 'Whether everything works and, if not, what fails', diagnosisTool],
  speed: ['Speed', 'How fast the data goes between the board and this device', speedTool],
  ping: ['Ping', 'Whether somebody answers, and how long they take', pingTool],
  route: ['Traceroute', 'The routers on the way to somewhere', routeTool],
  names: ['Name lookup', 'What the name servers know about a name or an address', lookupTool],
  port: ['Port', 'Whether a device accepts connections on a port', portTool],
  connections: ['Connections', 'Who the board is connected to, and which program it is', connectionsTool],
  devices: ['Devices', 'Who there is on the local network', devicesTool],
  services: ['Services', 'What the devices of the local network offer', servicesTool],
  arp: ['ARP table', 'The devices that the board has talked to lately', neighborsTool],
  wake: ['Wake', 'Wake-on-LAN: turning on the computers of the local network', wakeTool],
};

function networkTools(view, path = '') {
  const [, name, target = ''] = path.split('/');
  const chosen = NETWORK_TOOLS[name] ? name : 'check';
  const [, subtitle, build] = NETWORK_TOOLS[chosen];
  view.subtitle(subtitle);
  view.main.append(h('div', {}, h('div', { class: 'tabs', role: 'tablist' }, Object.entries(NETWORK_TOOLS).map(([other, [title]]) =>
    h('button', { type: 'button', role: 'tab', 'aria-selected': other === chosen, onclick: () => { location.hash = `#network/${other}`; } }, title)))));
  build(view, target);
}

/** As typed by a person, such as `https://català.cat/page`, for the board. */
function hostOf(text) {
  const name = text.trim().replace(/^[a-z]+:\/\//i, '').replace(/[/?#].*$/, '');
  if (/^[\x21-\x7e]*$/.test(name)) return name;
  try { return new URL(`http://${name}`).hostname; } catch { return name; }
}
const hostInput = (value, placeholder) => h('input', { value, placeholder, required: true, maxlength: 253, autocapitalize: 'none', autocomplete: 'off', spellcheck: 'false' });
const choice = (options, value) => h('select', {}, options.map(([key, text]) => h('option', { value: key, selected: key === value }, text)));
const labelled = (text, input) => h('label', { class: 'field' }, text, input);
const code = (text) => h('span', { class: 'mono' }, text);
const figures = (list) => h('div', { class: 'figures' }, list.map(([name, value]) => h('div', {}, h('span', { class: 'muted small' }, name), h('b', {}, value))));
const milliseconds = (time) => time < 1 ? '< 1 ms' : `${Math.round(time)} ms`;

/** Form that does something until it ends or "Stop" is pressed. `run` is given a function that tells it. */
function toolForm(view, name, picture, fields, run) {
  let current = null;
  const main = h('button', { class: 'primary', type: 'submit' });
  const draw = () => main.replaceChildren(icon(current ? 'stop' : picture), current ? 'Stop' : name);
  const form = h('form', {
    class: 'ask',
    async onsubmit(event) {
      event.preventDefault();
      if (current) {
        current.isStopped = main.disabled = true;
        return;
      }
      const own = current = { isStopped: false };
      draw();
      try {
        await run(() => own.isStopped || view.isOver);
      } catch (error) {
        if (!view.isOver) report(error);
      }
      current = null;
      main.disabled = false;
      draw();
    },
  }, fields, main);
  draw();
  view.main.append(h('section', { class: 'card' }, body(form)));
  return form;
}

/** Finds out the names of some addresses, a few at a time, and calls `done` after each one. */
const knownNames = new Map();
function nameFinder(view, done) {
  const MAX = 3, asked = new Set(), waiting = [];
  let running = 0;
  const next = async () => {
    if (running === MAX || !waiting.length || view.isOver) return;
    running++;
    const address = waiting.shift();
    // Without a name, the address is enough.
    const { name } = await board.json('net-name', address).catch(() => ({ name: '' }));
    if (name) knownNames.set(address, name);
    running--;
    if (view.isOver) return;
    done();
    next();
  };
  return (address) => {
    if (asked.has(address)) return;
    asked.add(address);
    waiting.push(address);
    next();
  };
}

async function sendPing(address, hops, size) {
  const { outcome, reason, source, time, hops: left } = await board.json('net-ping', address, hops, size);
  return { outcome, reason, source, time, left };
}

function pingTool(view, target) {
  const PAUSE = 1000, MAX_HOPS = 64, MAX_ROWS = 100;
  const host = hostInput(target, 'example.com or 192.168.1.1');
  const count = choice([['4', '4 times'], ['10', '10 times'], ['100', '100 times'], ['', 'Until stopped']], '4');
  const size = h('input', { type: 'number', min: 0, max: 1472, value: 56, required: true });
  const holder = h('div', { class: 'stack' });
  const form = toolForm(view, 'Ping', 'play', [labelled('Name or address', host), labelled('How many', count), labelled('Size, in bytes', size)], async (isOver) => {
    holder.replaceChildren();
    const name = hostOf(host.value), limit = Number(count.value) || Infinity, bytes = Number(size.value);
    const { address } = await board.json('net-resolve', name);
    const times = [], rows = [];
    let sent = 0, received = 0, fastest = Infinity, slowest = 0, total = 0;
    while (sent < limit && !isOver()) {
      const next = Date.now() + PAUSE;
      const { outcome, reason, source, time, left } = await sendPing(address, MAX_HOPS, bytes);
      if (view.isOver) return;
      const number = ++sent, isReply = outcome === 'reply';
      if (isReply) {
        received++;
        total += time;
        [fastest, slowest] = [Math.min(fastest, time), Math.max(slowest, time)];
      }
      times.push(isReply ? time : 0);
      if (times.length > 60) times.shift();
      const what = { reply: () => `answer from ${source}`, expired: () => `${source}: too many routers on the way`, unreachable: () => `${source}: ${reason}`, silence: () => 'no answer' }[outcome]();
      rows.unshift(h('tr', {}, h('td', { class: 'muted' }, number), h('td', { class: isReply ? '' : 'wrong' }, sentence(what)),
        h('td', { class: 'right nowrap' }, isReply ? milliseconds(time) : '—'), h('td', { class: 'right wide-only' }, isReply ? left : '')));
      rows.length = Math.min(rows.length, MAX_ROWS);
      holder.replaceChildren(card(name === address ? address : `${name} (${address})`, null,
        figures([['Sent', sent], ['Received', received], ['Lost', percent(1 - received / sent)],
          ...(received ? [['Fastest', milliseconds(fastest)], ['Average', milliseconds(total / received)], ['Slowest', milliseconds(slowest)]] : [])]),
        sent > 1 && received > 0 && chart(times, Math.max(10, ...times)),
        table(['#', 'Result', ['Time', 'right'], ['TTL', 'right wide-only']], rows)));
      while (sent < limit && !isOver() && Date.now() < next) await sleep(50);
    }
  });
  view.main.append(holder);
  if (target) form.requestSubmit();
  else host.focus();
}

function routeTool(view, target) {
  const MAX_HOPS = 30, TRIES = 3, SIZE = 32;
  const host = hostInput(target, 'example.com or 1.1.1.1');
  const holder = h('div', {});
  const form = toolForm(view, 'Trace', 'play', [labelled('Name or address', host)], async (isOver) => {
    holder.replaceChildren();
    const name = hostOf(host.value);
    const { address } = await board.json('net-resolve', name);
    const hops = [];
    let end = null;
    const draw = () => {
      if (view.isOver) return;
      const rows = hops.map((answers, i) => {
        const sources = [...new Set(answers.map(({ source }) => source).filter(Boolean))];
        return h('tr', {}, h('td', { class: 'muted' }, i + 1),
          h('td', {}, sources.length ? sources.map((source) => h('div', {}, knownNames.has(source) && h('span', { class: 'name' }, knownNames.get(source), ' '), code(source))) : h('span', { class: 'muted' }, 'No answer')),
          h('td', { class: 'right' }, answers.map(({ outcome, time }) => outcome === 'silence' ? '—' : milliseconds(time)).join(' · ')));
      });
      holder.replaceChildren(card(name === address ? address : `${name} (${address})`, end ? badge(...end) : h('span', { class: 'spinner' }), rows.length > 0 && table(['#', 'Router', ['Time', 'right']], rows)));
    };
    const findName = nameFinder(view, draw);
    draw();
    try {
      while (!end && !isOver()) {
        const hop = hops.length + 1;
        const answers = await Promise.all(Array.from({ length: TRIES }, () => sendPing(address, hop, SIZE)));
        hops.push(answers);
        const blocked = answers.find(({ outcome }) => outcome === 'unreachable');
        if (answers.some(({ outcome }) => outcome === 'reply')) end = [hop === 1 ? 'on the same network' : `it arrives after ${plural(hop - 1, 'router')}`, 'good'];
        else if (blocked) end = [blocked.reason, 'bad'];
        else if (hop === MAX_HOPS) end = [`no answer after ${MAX_HOPS} hops`, 'warn'];
        for (const { source } of answers) if (source) findName(source);
        draw();
      }
    } finally {
      end ??= ['stopped'];
      draw();
    }
  });
  view.main.append(holder);
  if (target) form.requestSubmit();
  else host.focus();
}

function lookupTool(view, target) {
  const USUAL = ['A', 'AAAA', 'MX', 'NS', 'TXT', 'SOA'];
  const KINDS = [['', 'The usual ones'], ['A', 'A: IPv4 address'], ['AAAA', 'AAAA: IPv6 address'], ['CNAME', 'CNAME: another name for it'], ['MX', 'MX: mail servers'], ['NS', 'NS: name servers'],
    ['PTR', 'PTR: name of an address'], ['SOA', 'SOA: who manages it'], ['SRV', 'SRV: services'], ['TXT', 'TXT: text']];
  const host = hostInput(target, 'example.com or 8.8.8.8'), kind = choice(KINDS, '');
  const server = h('input', { placeholder: 'the usual one', autocapitalize: 'none', autocomplete: 'off', spellcheck: 'false' });
  const holder = h('div', {});
  const form = toolForm(view, 'Look up', 'search', [labelled('Name or address', host), labelled('What', kind), labelled('Name server', server)], async (isOver) => {
    holder.replaceChildren();
    const name = hostOf(host.value), isAddress = /^[\d.]+$/.test(name);
    const kinds = isAddress ? ['PTR'] : kind.value ? [kind.value] : /\.local\.?$/i.test(name) ? ['A', 'AAAA'] : USUAL;
    const records = new Map();
    let from = '', time = 0, isPartial = false, failed = [];
    for (const one of kinds) {
      if (isOver()) break;
      let answer;
      try {
        answer = await board.json('net-lookup', name, one, hostOf(server.value));
      } catch (error) {
        // Some servers do not answer to everything.
        if (error.kind !== 'refused' || !records.size) throw error;
        failed.push(one);
        continue;
      }
      from = answer.server;
      time += answer.time;
      isPartial ||= answer.partial;
      // An alias comes with every kind.
      for (const record of answer.records) records.set([record.name.toLowerCase(), record.kind, record.value].join('\n'), record);
    }
    if (view.isOver) return;
    const rows = [...records.values()].map((record) => h('tr', {}, h('td', {}, badge(record.kind, 'accent')), h('td', { class: 'mono' }, record.value),
      h('td', { class: 'mono muted wide-only' }, record.name), h('td', { class: 'right nowrap wide-only' }, duration(record.lifetime))));
    holder.replaceChildren(card(name, from && h('span', { class: 'muted small' }, `${from === '224.0.0.251' ? 'from the local network' : `from ${from}`}, ${milliseconds(time)}`),
      isPartial && h('p', { class: 'hint-line muted' }, 'There are more, which did not fit in the answer.'),
      failed.length > 0 && h('p', { class: 'hint-line muted' }, `There is no answer for ${failed.join(', ')}.`),
      rows.length ? table(['Type', 'Value', ['Name', 'wide-only'], ['Valid for', 'right wide-only']], rows) : empty(isAddress ? 'The address has no name.' : 'The name exists, but has nothing of this type.')));
  });
  view.main.append(holder);
  if (target) form.requestSubmit();
  else host.focus();
}

/** What usually attends to each one. */
const USUAL_PORTS = { 21: 'FTP', 22: 'SSH', 25: 'mail', 53: 'names', 80: 'web', 443: 'https', 445: 'shared folders', 554: 'cameras', 631: 'printers', 1883: 'MQTT', 3306: 'MySQL', 3389: 'remote desktop',
  5432: 'PostgreSQL', 5900: 'VNC', 8080: 'web', 9100: 'printers' };

function portTool(view, target) {
  const MAX_ROWS = 50;
  const OUTCOMES = {
    open: ['open', 'good', 'Something accepts connections'],
    closed: ['closed', 'bad', 'The device is there, but nothing attends to this port'],
    silence: ['no answer', 'warn', 'The device is off, or something does not let the connection through'],
  };
  const host = hostInput('', 'example.com or 192.168.1.1');
  const port = h('input', { type: 'number', min: 1, max: 65535, required: true, placeholder: '80', list: 'usual-ports' });
  /** It can come with the port, such as `http://zeroos.local:88/`. */
  const fill = (text) => {
    const [, name, number] = text.trim().match(/^((?:[a-z]+:\/\/)?[^/?#:]+):(\d+)(?:[/?#].*)?$/i) ?? [, text];
    host.value = name;
    if (number) port.value = number;
  };
  host.addEventListener('change', () => fill(host.value));
  fill(target);
  const rows = [], holder = h('div', {});
  const form = toolForm(view, 'Check', 'play', [labelled('Name or address', host), labelled('Port', port),
    h('datalist', { id: 'usual-ports' }, Object.entries(USUAL_PORTS).map(([number, what]) => h('option', { value: number }, what)))], async () => {
    const name = hostOf(host.value), number = Number(port.value);
    const { address } = await board.json('net-resolve', name);
    const { outcome, time } = await board.json('net-connect', address, number);
    if (view.isOver) return;
    const [state, kind, meaning] = OUTCOMES[outcome];
    rows.unshift(h('tr', {}, h('td', {}, h('div', { class: 'name' }, name), name !== address && h('div', { class: 'mono muted small' }, address)),
      h('td', {}, h('div', {}, number), USUAL_PORTS[number] && h('div', { class: 'muted small' }, USUAL_PORTS[number])),
      h('td', {}, badge(state, kind), h('div', { class: 'muted small' }, meaning)), h('td', { class: 'right nowrap wide-only' }, outcome === 'silence' ? '—' : milliseconds(time))));
    rows.length = Math.min(rows.length, MAX_ROWS);
    holder.replaceChildren(card('Results', null, table(['Device', 'Port', 'Result', ['Time', 'right wide-only']], rows)));
  });
  view.main.append(holder);
  if (target && port.value) form.requestSubmit();
  else (target ? port : host).focus();
}
