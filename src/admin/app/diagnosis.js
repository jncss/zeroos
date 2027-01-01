/* ---------- Diagnosis of the network ---------- */

/** Two places that are always there, in case one of them is not. */
const INTERNET = ['1.1.1.1', '8.8.8.8'];
const KNOWN_NAME = 'example.com';

/** What the board refuses, such as going somewhere without a router, is also an answer. */
const orRefused = (answer) => answer.catch((error) => {
  if (error.kind !== 'refused') throw error;
  return { outcome: 'refused', error: error.message };
});

/**
 * In order: what comes after needs what is before. Each one gives how it is (`good`, `warn` or `bad`), what it has
 * found and, if something is wrong, what to do. `found` is for those that come after.
 */
const CHECKS = [
  ['Wi-Fi', async (found) => {
    const { wifi: link, network, time } = await board.json('status');
    Object.assign(found, { network, time });
    if (!link) return ['bad', 'Not connected', 'The board is not connected to the Wi-Fi network: look at the name and the password in “Settings”.'];
    const text = `${link.name}, ${link.signal} dBm`;
    if (link.second) return ['warn', `${text}, the second network`, 'The board could not connect to the first Wi-Fi network, and is using the second one.'];
    if (link.signal < -75) return ['warn', `${text}: weak`, 'The Wi-Fi signal is weak: put the board closer to the access point.'];
    return ['good', text];
  }],
  ['Address', async ({ network }) => network ? ['good', `${network.address}/${network.prefix}`] : ['bad', 'None', 'The board has no address: restart the router, or choose a fixed address in “Settings”.']],
  ['Router', async ({ network }) => {
    const COUNT = 10, TIME = 100, HURRY = 3;
    const router = network?.gateway;
    if (!router) return ['bad', 'Not known', 'The board does not know which the router is. With a fixed address, it goes in “net.gateway”, in “Settings”.'];
    const times = [];
    let sent = 0;
    while (sent < COUNT && (times.length || sent < HURRY)) {
      const { outcome, time } = await orRefused(sendPing(router, 64, 56));
      sent++;
      if (outcome === 'reply') times.push(time);
    }
    if (!times.length) {
      const isThere = (await board.json('net-neighbors')).some(({ address, valid }) => valid && address === router);
      return isThere ? ['good', `${router} is there, but does not answer to pings`] : ['bad', `${router} does not answer`, 'The router does not answer: check that it is on, and restart it.'];
    }
    const lost = sent - times.length, average = times.reduce((sum, time) => sum + time, 0) / times.length;
    const text = `${router}, ${milliseconds(average)} on average${lost ? `, ${lost} of ${sent} pings lost` : ''}`;
    if (lost > 1 || average > TIME) return ['warn', text, 'The connection with the router is bad: put the board closer to the access point, or choose another Wi-Fi channel on it.'];
    return ['good', text];
  }],
  ['Internet', async (found) => {
    for (const address of INTERNET) {
      const ping = await orRefused(sendPing(address, 64, 56));
      // Some networks do not let pings through.
      const answer = ping.outcome === 'reply' ? ping : await orRefused(board.json('net-connect', address, 443));
      if (answer.outcome !== 'reply' && answer.outcome !== 'open') continue;
      found.hasInternet = true;
      return ['good', `${address} answers in ${milliseconds(answer.time)}${answer === ping ? '' : ', but not to pings'}`];
    }
    return ['bad', `Neither ${INTERNET.join(' nor ')} answers`, 'The router is not letting the board reach the internet: see whether other devices can, and restart it.'];
  }],
  ['Names', async ({ network, hasInternet }) => {
    const find = (server) => orRefused(board.json('net-lookup', KNOWN_NAME, 'A', server));
    const own = await find('');
    if (own.records?.length) return ['good', `${own.server} finds ${KNOWN_NAME} in ${milliseconds(own.time)}`];
    const text = `${network?.dns || 'The name server'}: ${own.error ?? `it does not find ${KNOWN_NAME}`}`;
    const other = hasInternet && (await find(INTERNET[0])).records?.length;
    return ['bad', text, other ? `The name server does not work, but ${INTERNET[0]} does: choose that one on the router or, with a fixed address, in “net.dns”, in “Settings”.`
      : 'No name server answers: programs cannot find anything on the internet by its name.'];
  }],
  ['Date and time', async ({ time }) => time ? ['good', 'Known'] : ['bad', 'Not known', 'The time server does not answer: without the time, neither “Schedule” nor the “https” connections of the programs work. Another one can be chosen in “time.ntp”, in “Settings”.']],
];

function diagnosisTool(view) {
  const STATES = { good: 'fine', warn: 'could be better', bad: 'wrong' };
  const holder = h('div', { class: 'stack' });
  const about = h('p', { class: 'muted' }, 'It checks everything between the board and the internet, and says what fails. It takes a few seconds, or up to a minute if there are problems.');
  toolForm(view, 'Check', 'play', [about], async (isOver) => {
    const results = [], found = {};
    const draw = (running) => {
      if (view.isOver) return;
      const rows = results.map(([name, state, text]) => h('tr', {}, h('td', { class: 'name nowrap' }, name), h('td', {}, text), h('td', { class: 'right' }, badge(STATES[state], state))));
      if (running) rows.push(h('tr', {}, h('td', { class: 'name nowrap' }, running), h('td', { class: 'muted' }, 'Checking…'), h('td', {})));
      holder.replaceChildren(card('Result', running && h('span', { class: 'spinner' }), table(['What', 'Found', ['', 'right']], rows)));
    };
    for (const [name, check] of CHECKS) {
      draw(name);
      results.push([name, ...await check(found)]);
      if (isOver()) break;
    }
    draw();
    // The first one is usually why the others fail.
    const [, state, , advice] = results.find(([, state]) => state === 'bad') ?? results.find(([, state]) => state === 'warn') ?? [];
    if (advice) holder.prepend(h('div', { class: `banner ${state}` }, advice));
    else if (results.length === CHECKS.length) holder.prepend(h('div', { class: 'banner good' }, 'Everything works.'));
  });
  view.main.append(holder);
}
