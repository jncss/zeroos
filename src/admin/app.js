// Administration page of ZeroOS. It talks to src/admin.rs: both have to change together.
//
// Everything that comes from the board (names of networks and files, messages) is put in the page
// as text, never as HTML.
'use strict';

/* ---------- SHA-256, because browsers only offer theirs with HTTPS ---------- */

const ROUND_CONSTANTS = new Int32Array(64);
const FIRST_STATE = new Int32Array(8);
{
  // First bits of the decimals of the square and cube roots of the first prime numbers.
  const fraction = (value) => ((value - Math.floor(value)) * 2 ** 32) | 0;
  let count = 0;
  for (let n = 2; count < 64; n++) {
    let isPrime = true;
    for (let i = 2; i * i <= n; i++) if (n % i === 0) isPrime = false;
    if (!isPrime) continue;
    if (count < 8) FIRST_STATE[count] = fraction(Math.sqrt(n));
    ROUND_CONSTANTS[count++] = fraction(Math.cbrt(n));
  }
}
const WORDS = new Int32Array(64);

function compress(state, data, offset) {
  const w = WORDS;
  for (let i = 0; i < 16; i++, offset += 4) {
    w[i] = data[offset] << 24 | data[offset + 1] << 16 | data[offset + 2] << 8 | data[offset + 3];
  }
  for (let i = 16; i < 64; i++) {
    const x = w[i - 15], y = w[i - 2];
    const s0 = (x >>> 7 | x << 25) ^ (x >>> 18 | x << 14) ^ x >>> 3;
    const s1 = (y >>> 17 | y << 15) ^ (y >>> 19 | y << 13) ^ y >>> 10;
    w[i] = w[i - 16] + s0 + w[i - 7] + s1 | 0;
  }
  let a = state[0], b = state[1], c = state[2], d = state[3];
  let e = state[4], f = state[5], g = state[6], h = state[7];
  for (let i = 0; i < 64; i++) {
    const s1 = (e >>> 6 | e << 26) ^ (e >>> 11 | e << 21) ^ (e >>> 25 | e << 7);
    const first = h + s1 + (e & f ^ ~e & g) + ROUND_CONSTANTS[i] + w[i] | 0;
    const s0 = (a >>> 2 | a << 30) ^ (a >>> 13 | a << 19) ^ (a >>> 22 | a << 10);
    const second = s0 + (a & b ^ a & c ^ b & c) | 0;
    h = g; g = f; f = e; e = d + first | 0;
    d = c; c = b; b = a; a = first + second | 0;
  }
  state[0] += a; state[1] += b; state[2] += c; state[3] += d;
  state[4] += e; state[5] += f; state[6] += g; state[7] += h;
}

const toBytes = (state) => {
  const bytes = new Uint8Array(32);
  const view = new DataView(bytes.buffer);
  state.forEach((word, i) => view.setInt32(i * 4, word));
  return bytes;
};

/** Goes on from `state`, which has already taken `before` bytes, and ends. */
function finish(state, before, parts) {
  const block = new Uint8Array(64);
  let used = 0, total = before;
  for (const part of parts) {
    total += part.length;
    let at = 0;
    if (used > 0) {
      at = Math.min(64 - used, part.length);
      block.set(part.subarray(0, at), used);
      used += at;
      if (used === 64) { compress(state, block, 0); used = 0; }
    }
    if (used === 0) {
      for (; at + 64 <= part.length; at += 64) compress(state, part, at);
      block.set(part.subarray(at));
      used = part.length - at;
    }
  }
  block.fill(0, used);
  block[used] = 0x80;
  if (used >= 56) { compress(state, block, 0); block.fill(0); }
  const view = new DataView(block.buffer);
  view.setUint32(56, Math.floor(total / 2 ** 29));
  view.setUint32(60, total * 8 >>> 0);
  compress(state, block, 0);
  return toBytes(state);
}

const sha256 = (...parts) => finish(FIRST_STATE.slice(), 0, parts);

function hmacKey(key) {
  const block = new Uint8Array(64);
  block.set(key.length > 64 ? sha256(key) : key);
  const start = (mask) => {
    const state = FIRST_STATE.slice();
    compress(state, block.map((byte) => byte ^ mask), 0);
    return state;
  };
  const inner = start(0x36), outer = start(0x5C);
  return (...parts) => finish(outer.slice(), 64, [finish(inner.slice(), 64, parts)]);
}
const hmac = (key, ...parts) => hmacKey(key)(...parts);

/** PBKDF2 */
async function slowKey(password, salt, rounds) {
  const sign = hmacKey(utf8(password));
  let last = sign(salt, Uint8Array.of(0, 0, 0, 1));
  const key = last.slice();
  for (let i = 1; i < rounds; i++) {
    last = sign(last);
    for (let j = 0; j < 32; j++) key[j] ^= last[j];
    if (i % 5000 === 0) await sleep(0); // so that the page does not freeze
  }
  return key;
}

const encoder = new TextEncoder(), decoder = new TextDecoder();
const utf8 = (text) => encoder.encode(text);
const hex = (bytes) => Array.from(bytes, (byte) => byte.toString(16).padStart(2, '0')).join('');
const fromHex = (text) => Uint8Array.from(text.match(/../g) ?? [], (pair) => parseInt(pair, 16));
const concat = (...parts) => {
  const all = new Uint8Array(parts.reduce((size, part) => size + part.length, 0));
  let at = 0;
  for (const part of parts) { all.set(part, at); at += part.length; }
  return all;
};
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

/** Encrypts something or, the second time, leaves it as it was. */
function applyMask(key, direction, count, content) {
  // The key, the direction, the count and the number of the block: all of it is a single block.
  const block = new Uint8Array(64);
  const view = new DataView(block.buffer);
  block.set(key);
  block[32] = direction;
  view.setBigUint64(33, BigInt(count), true);
  block[45] = 0x80;
  view.setUint32(60, 45 * 8);
  const state = new Int32Array(8);
  for (let start = 0, index = 0; start < content.length; start += 32, index++) {
    view.setUint32(41, index, true);
    state.set(FIRST_STATE);
    compress(state, block, 0);
    const end = Math.min(start + 32, content.length);
    for (let i = start; i < end; i++) {
      content[i] ^= state[i - start >> 2] >>> 24 - (i - start & 3) * 8;
    }
  }
}

/* ---------- Talking to the board ---------- */

class Failure extends Error {
  constructor(kind, message) { super(message); this.kind = kind; }
}
const explain = (error) => error instanceof Error ? error.message : String(error);

async function request(path, options = {}, limit = 15000) {
  try {
    const answer = await fetch(path, { cache: 'no-store', signal: AbortSignal.timeout(limit), ...options });
    return { code: answer.status, headers: answer.headers, content: new Uint8Array(await answer.arrayBuffer()) };
  } catch {
    throw new Failure('offline', 'The board does not answer');
  }
}

const board = {
  /** User and key, which only last as long as this tab, to sign in again after a restart. */
  identity: null,
  session: null,
  start: null,

  async hello(limit) {
    const { code, content } = await request('/api/hello', {}, limit);
    if (code !== 200) throw new Failure('offline', 'The board does not answer');
    return JSON.parse(decoder.decode(content));
  },

  async signInWith(user, password) {
    const { salt, rounds } = await this.hello();
    await this.signIn({ user, key: hex(await slowKey(password, fromHex(salt), rounds)) });
  },

  async signIn(identity) {
    const { nonce, start } = await this.hello();
    const own = crypto.getRandomValues(new Uint8Array(16));
    const both = concat(fromHex(nonce), own);
    const key = fromHex(identity.key);
    const proof = hmac(key, utf8(`login\n${identity.user}\n`), both);
    const body = [identity.user, nonce, hex(own), hex(proof)].join('\n');
    const { code, content } = await request('/api/login', { method: 'POST', body });
    const text = decoder.decode(content);
    if (code !== 200) throw new Failure(code === 403 ? 'rejected' : 'error', sentence(text));
    const answer = JSON.parse(text);
    const sessionKey = hmac(key, utf8('session\n'), both);
    if (hex(hmac(sessionKey, utf8('board'))) !== answer.proof) {
      throw new Failure('error', 'This is not the board: somebody is answering in its place');
    }
    this.session = {
      number: answer.session,
      sign: hmacKey(hmac(sessionKey, utf8('signature'))),
      mask: hmac(sessionKey, utf8('encryption')),
      count: 0,
    };
    this.start = start;
    this.identity = identity;
    sessionStorage.setItem('identity', JSON.stringify(identity));
  },

  forget() {
    this.identity = this.session = null;
    sessionStorage.removeItem('identity');
  },

  /** Asks for something. The answer is made of bytes. */
  async ask(action, parameters = [], content = new Uint8Array(0), isRetry = false) {
    const session = this.session;
    if (!session) throw new Failure('signed-out', 'You have to sign in');
    const count = ++session.count;
    const body = concat(utf8(parameters.join('\t') + '\n'), content);
    applyMask(session.mask, 0, count, body);
    const signature = hex(session.sign(utf8(`request\n${action}\n${count}\n`), body));
    const headers = { 'X-Session': session.number, 'X-Count': count, 'X-Signature': signature };
    const answer = await request(`/api/${action}`, { method: 'POST', headers, body }, 60000);
    if (answer.code === 401 && !isRetry && this.identity) {
      // The board has restarted, or the session has not been used for some time.
      if (this.session === session) await this.signInAgain();
      return this.ask(action, parameters, content, true);
    }
    if (answer.code === 401) throw new Failure('signed-out', 'The session has ended');
    const expected = hex(session.sign(utf8(`answer\n${answer.code}\n${count}\n`), answer.content));
    if (answer.headers.get('X-Signature') !== expected) {
      throw new Failure('error', 'The answer of the board has been changed on the way');
    }
    applyMask(session.mask, 1, count, answer.content);
    if (answer.code !== 200) throw new Failure('refused', sentence(decoder.decode(answer.content)));
    return answer.content;
  },

  /** Only once, even if several requests need it. */
  signInAgain() {
    this.signingIn ??= this.signIn(this.identity).finally(() => { this.signingIn = null; });
    return this.signingIn;
  },

  async json(action, ...parameters) {
    return JSON.parse(decoder.decode(await this.ask(action, parameters)));
  },
};

/* ---------- Building the page ---------- */

const ICONS = {
  overview: 'M4 13h6V4H4zM14 20h6v-9h-6zM4 20h6v-3H4zM14 7h6V4h-6z',
  programs: 'M5 5h14v14H5zM9 9h6v6H9zM9 2v3M15 2v3M9 19v3M15 19v3M2 9h3M2 15h3M19 9h3M19 15h3',
  schedule: 'M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM12 7v5l3.500 2',
  files: 'M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z',
  file: 'M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8zM14 3v5h5',
  wifi: 'M2.5 9a14 14 0 0 1 19 0M5.8 12.6a9 9 0 0 1 12.4 0M9 16.1a4.4 4.4 0 0 1 6 0M12 19.5h.01',
  settings: 'M4 7h9M17 7h3M4 17h3M11 17h9M15 9.500a2.500 2.500 0 1 0 0-5 2.500 2.500 0 0 0 0 5zM9 19.500a2.500 2.500 0 1 0 0-5 2.500 2.500 0 0 0 0 5z',
  update: 'M12 16V4M7 9l5-5 5 5M4 16v3a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-3',
  console: 'M4 5h16v14H4zM7.500 9.500l2.500 2.500-2.500 2.500M12.500 14.500h4',
  logs: 'M4 6h16M4 12h16M4 18h10',
  full: 'M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5',
  power: 'M12 3v9M6.600 6.600a8 8 0 1 0 10.800 0',
  restart: 'M20 11a8 8 0 1 0-2.300 6.300M20 5v6h-6',
  theme: 'M20 14.500A8 8 0 0 1 9.500 4a8 8 0 1 0 10.500 10.500z',
  leave: 'M9 4H6a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h3M15 8l4 4-4 4M19 12H9',
  play: 'M7 4.500v15l12-7.500z',
  stop: 'M6 6h12v12H6z',
  trash: 'M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v5M14 11v5',
  edit: 'M4 20h4L19 9l-4-4L4 16zM13 7l4 4',
  rename: 'M4 7V5h12v2M10 5v14M7.500 19h5M19 4v16',
  move: 'M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2zM8 13h8M13 10l3 3-3 3',
  copy: 'M9 9h11v11H9zM15 9V4H4v11h5',
  download: 'M12 4v12M7 11l5 5 5-5M4 20h16',
  plus: 'M12 5v14M5 12h14',
  menu: 'M4 6h16M4 12h16M4 18h16',
  eye: 'M2 12s3.600-6.500 10-6.500S22 12 22 12s-3.600 6.500-10 6.500S2 12 2 12zM12 14.500a2.500 2.500 0 1 0 0-5 2.500 2.500 0 0 0 0 5z',
  lock: 'M6 11h12v9H6zM8.500 11V8a3.500 3.500 0 0 1 7 0v3',
  cpu: 'M6 6h12v12H6zM10 10h4v4h-4zM9 3v3M15 3v3M9 18v3M15 18v3M3 9h3M3 15h3M18 9h3M18 15h3',
  memory: 'M3 8h18v8H3zM7 16v3M12 16v3M17 16v3M7 11v2M12 11v2M17 11v2',
  heat: 'M14 14.500V5a2 2 0 0 0-4 0v9.500a4 4 0 1 0 4 0zM12 10v7',
  card: 'M7 3h7l5 5v13H7a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2zM10 6v3M13 6v3',
  search: 'M11 18a7 7 0 1 0 0-14 7 7 0 0 0 0 14zM20 20l-4-4',
  up: 'M12 19V6M6 11l6-6 6 6',
  down: 'M12 5v13M6 13l6 6 6-6',
};

/** Creates an element. In `attributes`, those that start with `on` are functions. */
function h(tag, attributes = {}, ...children) {
  const element = document.createElement(tag);
  for (const [name, value] of Object.entries(attributes)) {
    if (value === null || value === undefined) continue;
    // These need the words.
    if (name.startsWith('aria-')) element.setAttribute(name, value);
    else if (value === false) continue;
    else if (name.startsWith('on')) element.addEventListener(name.slice(2), value);
    else if (name === 'value') element.value = value;
    else element.setAttribute(name, value === true ? '' : value);
  }
  element.append(...children.flat(Infinity).filter((child) => child !== null && child !== undefined && child !== false));
  return element;
}
/** Marks the chosen element of a list. */
function mark(element, isCurrent) {
  if (isCurrent) element.setAttribute('aria-current', 'true');
  else element.removeAttribute('aria-current');
}
function svg(tag, attributes, ...children) {
  const element = document.createElementNS('http://www.w3.org/2000/svg', tag);
  for (const [name, value] of Object.entries(attributes)) element.setAttribute(name, value);
  element.append(...children);
  return element;
}
const icon = (name) => svg('svg', { class: 'icon', viewBox: '0 0 24 24', 'aria-hidden': 'true' }, svg('path', { d: ICONS[name] }));

const sentence = (text) => text ? text[0].toUpperCase() + text.slice(1) : text;
const button = (text, name, onclick, kind = '') => h('button', { type: 'button', class: kind, onclick }, name && icon(name), text);
const iconButton = (title, name, onclick, kind = '') =>
  h('button', { type: 'button', class: `plain ${kind}`, title, 'aria-label': title, onclick }, icon(name));
const badge = (text, kind = '', hasDot = false) => h('span', { class: `badge ${kind}` }, hasDot && h('i', { class: 'dot' }), text);
const card = (title, actions, ...content) =>
  h('section', { class: 'card' }, title && h('header', {}, h('h2', { class: 'grow' }, title), actions), content);
const body = (...content) => h('div', { class: 'body' }, content);
const empty = (text) => h('p', { class: 'empty' }, text);
const pairs = (rows) => h('dl', {}, rows.map(([name, value]) => [h('dt', {}, name), h('dd', {}, value || '—')]));
const table = (heads, rows) => h('div', { class: 'scroll' }, h('table', {},
  h('thead', {}, h('tr', {}, heads.map((head) => {
    const [text, kind = ''] = [head].flat();
    return h('th', { class: kind }, text);
  }))), h('tbody', {}, rows)));

function bar(share, limits = [2, 2]) {
  const fill = h('i');
  const percent = Math.max(0, Math.min(1, share || 0));
  fill.style.width = `${percent * 100}%`;
  return h('div', { class: `bar ${percent >= limits[1] ? 'bad' : percent >= limits[0] ? 'warn' : ''}` }, fill);
}
function signalBars(dbm) {
  const level = dbm >= -55 ? 4 : dbm >= -67 ? 3 : dbm >= -78 ? 2 : 1;
  return h('span', { class: 'signal', title: `${dbm} dBm` }, [1, 2, 3, 4].map((n) => h('i', { class: n <= level ? 'on' : '' })));
}
/** `values` go from 0 to `max`. */
function chart(values, max = 1) {
  const WIDTH = 100, HEIGHT = 40, MAX = 60;
  const points = values.slice(-MAX).map((value, i, { length }) => {
    const x = WIDTH - (length - 1 - i) * WIDTH / (MAX - 1);
    return `${x.toFixed(2)},${(HEIGHT - 2 - Math.min(1, value / max) * (HEIGHT - 6)).toFixed(2)}`;
  });
  const picture = svg('svg', { class: 'chart', viewBox: `0 0 ${WIDTH} ${HEIGHT}`, preserveAspectRatio: 'none', 'aria-hidden': 'true' });
  if (points.length > 1) {
    const line = `M${points.join('L')}`;
    const start = points[0].split(',')[0];
    picture.append(svg('path', { class: 'fill', d: `${line}L${WIDTH},${HEIGHT}L${start},${HEIGHT}Z` }), svg('path', { class: 'line', d: line }));
  }
  return picture;
}

function size(bytes) {
  const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB'];
  let unit = 0;
  while (bytes >= 1023.5 && unit < units.length - 1) { bytes /= 1024; unit++; } // it would be rounded to 1024
  return `${unit && bytes < 100 ? bytes.toFixed(1) : Math.round(bytes)} ${units[unit]}`;
}
function duration(seconds) {
  seconds = Math.floor(seconds);
  const parts = [[86400, 'd'], [3600, 'h'], [60, 'min'], [1, 's']];
  const first = parts.findIndex(([unit]) => seconds >= unit);
  if (first < 0) return '0 s';
  return parts.slice(first, first + 2).map(([unit, name], i) => {
    const count = Math.floor((i ? seconds % parts[first][0] : seconds) / unit);
    return i && !count ? '' : `${count} ${name}`;
  }).join(' ').trim();
}
const percent = (share) => `${Math.round(share * 100)}%`;

/* ---------- Messages and questions ---------- */

function toast(text, kind = '') {
  const message = h('div', { class: `toast ${kind}` }, h('div', { class: 'grow' }, text));
  document.getElementById('toasts').append(message);
  setTimeout(() => message.remove(), kind === 'bad' ? 9000 : 4500);
}
/**
 * Message with a bar, for something that takes a while. If it can be cancelled, there is a button
 * for it, and the next `set` fails.
 */
function progress(text, canCancel = false) {
  let isCancelled = false;
  const label = h('div', {}, text), holder = h('div', {}, bar(0));
  const cancel = canCancel && button('Cancel', null, () => {
    isCancelled = true;
    cancel.disabled = true;
    label.textContent = 'Cancelling…';
  });
  const message = h('div', { class: 'toast' }, h('div', { class: 'grow' }, label, holder), cancel);
  document.getElementById('toasts').append(message);
  return {
    label(text) { label.textContent = text; },
    set(share) {
      if (isCancelled) throw new Failure('cancelled', 'Cancelled');
      holder.firstChild.firstChild.style.width = `${share * 100}%`;
    },
    get isCancelled() { return isCancelled; },
    end() { message.remove(); },
  };
}

/** Shows a dialog. `onsubmit` can return an error to keep it open. */
function dialog({ title, content = [], accept = 'Accept', kind = '', isWide = false, onsubmit = () => null }) {
  return new Promise((resolve) => {
    let result = null;
    const problem = h('p', { class: 'banner bad hidden' });
    const confirm = h('button', { class: `primary ${kind}`, type: 'submit' }, accept);
    const form = h('form', {
      async onsubmit(event) {
        event.preventDefault();
        confirm.disabled = true;
        try {
          result = await onsubmit() ?? true;
          box.close();
        } catch (error) {
          problem.textContent = explain(error);
          problem.classList.remove('hidden');
          confirm.disabled = false;
        }
      },
    }, h('h2', {}, title), content, problem,
      h('footer', {}, h('button', { type: 'button', onclick: () => box.close() }, 'Cancel'), confirm));
    const box = h('dialog', { class: isWide ? 'wide' : '', onclose() { box.remove(); resolve(result); } }, form);
    document.body.append(box);
    box.showModal();
  });
}
const ask = (title, text, accept, kind = '') => dialog({ title, content: [h('p', { class: 'muted' }, text)], accept, kind });
async function askText(title, label, value, accept, action) {
  const input = h('input', { value, required: true, autocomplete: 'off', spellcheck: 'false' });
  const answer = dialog({ title, content: [h('label', { class: 'field' }, label, input)], accept, onsubmit: () => action(input.value.trim()) });
  input.focus();
  const dot = value.lastIndexOf('.');
  input.setSelectionRange(0, dot > 0 ? dot : value.length);
  return answer;
}

/** Runs something from a button, and tells if it goes wrong. */
async function attempt(action, done) {
  try {
    const result = await action();
    if (done) toast(done);
    return result ?? true;
  } catch (error) {
    if (error.kind === 'signed-out') return showLogin(explain(error)), null;
    toast(explain(error), error.kind === 'cancelled' ? '' : 'bad');
    return null;
  }
}

/* ---------- Restarting ---------- */

let cover = null;
function showCover(title, text, hasSpinner = true, ...more) {
  cover?.remove();
  cover = h('div', { class: 'cover', role: 'alert' }, h('div', {}, hasSpinner && h('div', { class: 'spinner' }), h('h1', {}, title), h('p', { class: 'muted' }, text), more));
  document.body.append(cover);
}
const hideCover = () => { cover?.remove(); cover = null; };

/** Waits until the board has started again, and signs in. */
async function waitForRestart(title, text, password = null) {
  const old = board.start, { identity } = board;
  showCover(title, text);
  board.isLeaving = true;
  try {
    for (;;) {
      await sleep(1000);
      const hello = await board.hello(3000).catch(() => null);
      if (!hello || hello.start === old) continue;
      try {
        await board.signIn(identity);
      } catch (error) {
        if (error.kind === 'offline') continue;
        if (!password || error.kind !== 'rejected') throw error;
        await board.signInWith(password.user, password.password);
      }
      return await board.json('status');
    }
  } finally {
    board.isLeaving = false;
    hideCover();
  }
}

/** The same, if there is something to try out: being here again proves that it works. */
async function waitForTrial(subject, password) {
  const back = `If something goes wrong, the board goes back to the previous ${subject} by itself: it can take up to 4 minutes.`;
  const status = await waitForRestart(`Trying out the new ${subject}`, `The board is restarting. ${back}`, password);
  if (!status.trial.active) {
    const reason = status.trial.error ? `: ${status.trial.error}` : '';
    throw new Failure('refused', `The new ${subject} did not work, and the board has gone back to the previous one${reason}`);
  }
  await board.json('confirm');
}

async function restartBoard() {
  if (!await ask('Restart the board?', 'The programs stop, and those of the start begin again. It takes about 15 seconds.', 'Restart')) return;
  await attempt(async () => {
    await board.json('restart');
    await waitForRestart('Restarting', 'This page comes back by itself.');
  }, 'The board has restarted');
  show();
}
async function powerOff() {
  if (!await ask('Turn off the board?', 'To start it again, you have to unplug it and plug it in.', 'Turn off', 'danger')) return;
  if (!await attempt(() => board.json('power-off'))) return;
  board.isLeaving = true;
  showCover('Turning off', 'Wait a moment before unplugging the board.');
  await sleep(8000);
  showCover('The board is off', 'You can unplug it. To start it again, plug it in.', false,
    button('Try to connect', 'restart', () => location.reload()));
}

/* ---------- Files ---------- */

const PIECE = 256 * 1024;
/** Up to this size, a file is written in one go: either the old one or the new one is left. */
const WHOLE = 1024 * 1024;

async function readFile(path, total = 0, onprogress = () => {}) {
  const parts = [];
  for (let position = 0; ;) {
    const part = await board.ask('read', [path, position]);
    parts.push(part);
    position += part.length;
    onprogress(total ? position / total : 1);
    if (part.length < PIECE) return concat(...parts);
  }
}
async function writeFile(path, content, onprogress = () => {}) {
  if (content.length <= WHOLE) return void await board.ask('write', [path], content);
  // Under another name until it is complete.
  const part = `${path}.part`;
  try {
    for (let start = 0; start < content.length; start += PIECE) {
      const piece = content.subarray(start, start + PIECE);
      await (start ? board.ask('append', [part, start], piece) : board.ask('write', [part], piece));
      onprogress(Math.min(1, (start + PIECE) / content.length));
    }
    await board.ask('rename', [part, path, 'replace']);
  } catch (error) {
    await board.ask('remove', [part]).catch(() => {});
    throw error;
  }
}
/** The board copies it by itself, without the content coming here. */
async function copyFile(from, to, total, canReplace, onprogress) {
  if (total <= WHOLE) {
    if ((await board.json('copy', from, to, 0, canReplace ? 'replace' : '')).done) return;
    canReplace = true; // it has just grown
  }
  let part = `${to}.part`;
  if (part.toLowerCase() === from.toLowerCase()) part += '.part';
  try {
    for (let position = 0, done = false; !done;) {
      ({ position, done } = await board.json('copy', from, part, position, 'replace'));
      onprogress(Math.min(1, position / total));
    }
    await board.json('rename', part, to, canReplace ? 'replace' : '');
  } catch (error) {
    await board.ask('remove', [part]).catch(() => {});
    throw error;
  }
}
function save(name, content) {
  const url = URL.createObjectURL(new Blob([content]));
  h('a', { href: url, download: name }).click();
  setTimeout(() => URL.revokeObjectURL(url), 10000);
}
const download = (path, total) => attempt(async () => {
  const name = path.split('/').pop();
  const message = progress(`Downloading ${name}`, true);
  try { save(name, await readFile(path, total, message.set)); } finally { message.end(); }
});
/** Sends some files to a directory. Returns how many have arrived. */
async function upload(directory, files) {
  const arrived = [];
  const message = progress('', true);
  for (const file of files) {
    const isDone = await attempt(async () => {
      message.set(0); // those that come after a cancelled one are not sent
      message.label(`Sending ${file.name}`);
      const content = new Uint8Array(await file.arrayBuffer());
      await writeFile(`${directory}/${file.name}`, content, message.set);
    });
    if (isDone) arrived.push(file.name);
    else if (message.isCancelled) break;
  }
  message.end();
  if (arrived.length) toast(arrived.length === 1 ? `${arrived[0]} is on the card` : `${arrived.length} files are on the card`);
  return arrived.length;
}
function chooseFiles(accept, isMultiple, action) {
  const input = h('input', { type: 'file', accept, multiple: isMultiple, onchange: () => input.files.length && action([...input.files]) });
  input.click();
}
/** Lets files be dropped on an element. */
function droppable(element, action) {
  let depth = 0;
  const move = (change) => { depth = Math.max(0, depth + change); element.classList.toggle('dragging', depth > 0); };
  element.addEventListener('dragenter', (event) => { event.preventDefault(); move(1); });
  element.addEventListener('dragover', (event) => event.preventDefault());
  element.addEventListener('dragleave', () => move(-1));
  element.addEventListener('drop', (event) => {
    event.preventDefault();
    move(-depth);
    const files = [...event.dataTransfer.files];
    if (files.length) action(files);
  });
  return element;
}
/** Text of a file, or nothing if it is not text. */
function asText(content) {
  try {
    const text = new TextDecoder('utf-8', { fatal: true }).decode(content);
    return /[\u0000-\u0008\u000e-\u001f]/.test(text) ? null : text;
  } catch { return null; }
}

/* ---------- Code in colours ---------- */

/** What the pieces of a language are like. The first one that fits counts. */
const LANGUAGES = (() => {
  const words = (text) => String.raw`\b(?:${text.replaceAll(' ', '|')})\b`;
  const language = (kinds) => new RegExp(Object.entries(kinds).map(([kind, pattern]) => `(?<${kind}>${pattern})`).join('|'), 'g');
  // What is not closed goes on until the end. The limits are so that no text, however odd, takes long.
  const slashes = String.raw`\/\/[^\n]*|\/\*[\s\S]*?(?:\*\/|$)`, hash = String.raw`(?<!\S)#[^\n]*`;
  const double = String.raw`"(?:\\[\s\S]|[^"\\])*(?:"|$)`, inLine = String.raw`"(?:\\.|[^"\\\n])*"?|'(?:\\.|[^'\\\n])*'?`;
  const number = String.raw`\b\d\w*(?:\.\d\w*)?`, type = String.raw`\b[A-Z]\w*`;
  const rust = language({
    comment: slashes, string: String.raw`\bb?r(?<hashes>#*)"[\s\S]*?(?:"\k<hashes>|$)|\bb?${double}|${double}|\bb'(?:\\.|[^\\'\n])'|'(?:\\(?:u\{\w*\}|x\w\w|.)|[^\\'\n])'`,
    extra: String.raw`#!?\[[^\]\n]{0,200}\]|\b[a-z_]\w*!(?!=)`, number,
    keyword: words('as async await break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut pub ref return self static struct super trait true type unsafe use where while'),
    type: String.raw`${words('bool char str [iu](?:8|16|32|64|128|size) f32 f64')}|${type}|'[a-z_]\w*`,
  });
  const c = language({
    comment: slashes, extra: String.raw`(?<![^\n])[ \t]*#[ \t]*\w+`, string: inLine, number,
    keyword: words('auto break case catch class const constexpr continue default delete do else enum extern false for goto if inline namespace new nullptr private protected public return sizeof static struct switch template this throw true try typedef typename union using virtual volatile while NULL'),
    type: String.raw`${words('bool char double float int long short signed unsigned void \\w+_t')}|${type}`,
  });
  const script = language({
    comment: slashes, string: String.raw`${inLine}|${'`'}(?:\\[\s\S]|[^${'`'}\\])*(?:${'`'}|$)`, number,
    keyword: words('async await break case catch class const continue default delete do else export extends false finally for from function if import in instanceof interface let new null of return static super switch this throw true try type typeof undefined var void while yield'), type,
  });
  const python = language({
    comment: '#[^\\n]*', string: String.raw`"""[\s\S]*?(?:"""|$)|'''[\s\S]*?(?:'''|$)|${inLine}`, extra: String.raw`(?<![^\n])[ \t]*@[\w.]+`, number,
    keyword: words('and as assert async await break class continue def del elif else except False finally for from global if import in is lambda None nonlocal not or pass raise return self True try while with yield'), type,
  });
  const shell = language({
    comment: hash, string: String.raw`${double}|'[^']*(?:'|$)`, extra: String.raw`\$(?:\w+|\{[^}\n]{0,200}\}|[#?@*!$])`, number,
    keyword: words('case do done elif else esac exit export fi for function if in local return then while'),
  });
  const pairs = language({
    comment: String.raw`(?<!\S)[#;][^\n]*`, type: String.raw`(?<![^\n])[ \t]*\[[^\n]*\]`, extra: String.raw`(?<![^\n])[ \t-]*[\w."-]+(?=[ \t]*[=:])`, string: inLine, number, keyword: words('true false null yes no'),
  });
  const json = language({ extra: String.raw`"(?:\\.|[^"\\\n])*"(?=\s*:)`, string: String.raw`"(?:\\.|[^"\\\n])*"?`, number, keyword: words('true false null') });
  const css = language({ comment: String.raw`\/\*[\s\S]*?(?:\*\/|$)`, string: inLine, keyword: String.raw`@[\w-]+|!important`, number: String.raw`#[\da-fA-F]{3,8}\b|(?<![\w-])-?\d*\.?\d+(?:%|\w*)`, extra: String.raw`(?<![\w-])[\w-]{1,60}(?=\s{0,9}:[^{};]{0,300}[;}])` });
  const markup = language({ comment: String.raw`<!--[\s\S]*?(?:-->|$)`, keyword: String.raw`<[\/!?]?[\w:-]+|[\/?]?>`, extra: String.raw`(?<![\w:-])[\w:-]{1,60}(?==["'])`, string: String.raw`(?<==)(?:"[^"]*"|'[^']*')` });
  return { rs: rust, c, h: c, cpp: c, hpp: c, ino: c, js: script, mjs: script, ts: script, py: python, sh: shell, toml: pairs, ini: pairs, conf: pairs, yaml: pairs, yml: pairs, json, css, html: markup, xml: markup, svg: markup };
})();

/** The text in pieces, each one with its kind. */
function* colour(text, language) {
  let end = 0;
  for (const match of text.matchAll(language)) {
    if (!match[0]) continue;
    if (match.index > end) yield [text.slice(end, match.index), ''];
    yield [match[0], Object.keys(match.groups).find((kind) => match.groups[kind] !== undefined && kind !== 'hashes')];
    end = match.index + match[0].length;
  }
  if (end < text.length) yield [text.slice(end), ''];
}

/** Where a file is written: `area`, and `element` with what has to be shown. The colours are under the
 *  text, which cannot be seen, so that writing, choosing and undoing are those of the browser. */
function editor(name, text, attributes) {
  /** With more, writing would be slow. */
  const MAX_COLOURED = 100 * 1024;
  const area = h('textarea', { rows: 24, spellcheck: 'false', 'aria-label': name, ...attributes });
  area.value = text;
  area.setSelectionRange(0, 0); // otherwise, it opens at the end
  const extension = name.split('.').pop().toLowerCase();
  if (!Object.hasOwn(LANGUAGES, extension) || text.length > MAX_COLOURED) return { area, element: area };
  const code = h('code', {});
  const draw = () => {
    const pieces = area.value.length > MAX_COLOURED ? [[area.value, '']] : [...colour(area.value, LANGUAGES[extension])];
    code.replaceChildren(...pieces.map(([piece, kind]) => kind ? h('span', { class: `is-${kind}` }, piece) : piece));
  };
  area.wrap = 'off';
  area.addEventListener('input', draw);
  area.addEventListener('scroll', () => { code.style.transform = `translate(${-area.scrollLeft}px, ${-area.scrollTop}px)`; });
  draw();
  return { area, element: h('div', { class: 'code' }, h('pre', { 'aria-hidden': 'true' }, code), area) };
}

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

/* ---------- Views ---------- */

const history = { cpu: [], memory: [], heat: [] };
let about = null, status = null, storage = null, lastCores = null;

async function refreshStatus() {
  const now = await board.json('status');
  if (lastCores && now.uptime > lastCores.uptime) {
    const elapsed = (now.uptime - lastCores.uptime) * 1000;
    now.load = now.cores.map((busy, i) => Math.max(0, Math.min(1, (busy - lastCores.cores[i]) / elapsed)));
    history.cpu.push(now.load.reduce((sum, load) => sum + load, 0) / now.load.length);
  } else if (lastCores) {
    // It has restarted.
    for (const list of Object.values(history)) list.length = 0;
    about = null;
  }
  lastCores = now;
  history.memory.push(1 - now.memory_free / now.memory_total);
  if (now.temperature) history.heat.push(now.temperature / 1000);
  for (const list of Object.values(history)) if (list.length > 60) list.shift();
  status = now;
}

const VIEWS = {
  overview: { title: 'Overview', icon: 'overview', build: overview },
  programs: { title: 'Programs', icon: 'programs', build: programs },
  schedule: { title: 'Schedule', icon: 'schedule', build: schedule },
  files: { title: 'Files', icon: 'files', build: files },
  wifi: { title: 'Wi-Fi', icon: 'wifi', build: wifi },
  settings: { title: 'Settings', icon: 'settings', build: settings },
  update: { title: 'Update', icon: 'update', build: update },
  console: { title: 'Console', icon: 'console', build: terminal },
  logs: { title: 'Logs', icon: 'logs', build: logs },
};

function overview(view) {
  const content = h('div', { class: 'grid' });
  view.main.append(content);
  view.actions.append(button('Restart', 'restart', restartBoard), button('Turn off', 'power', powerOff, 'danger'));
  const stat = (name, title, value, unit, note, picture) => h('section', { class: 'card third' }, h('div', { class: 'stat' },
    h('div', { class: 'label' }, icon(name), title), h('div', { class: 'value' }, value, unit && h('small', {}, unit)),
    h('div', { class: 'note muted small' }, note), picture));
  const draw = () => {
    if (!status) return;
    const { trial, network, wifi: link } = status;
    const used = status.memory_total - status.memory_free;
    const load = history.cpu.at(-1);
    const problems = [[0, 'the voltage is too low'], [1, 'the clock is limited'], [2, 'the clock is lowered'], [3, 'it is too hot']]
      .filter(([bit]) => status.throttling >> bit & 1).map(([, text]) => text);
    const before = [[16, 'low voltage'], [18, 'lowered clock'], [19, 'too hot']].filter(([bit]) => status.throttling >> bit & 1).map(([, text]) => text);
    content.replaceChildren(...[
      stat('cpu', 'Processor', load === undefined ? '…' : Math.round(load * 100), '%', status.clock ? `${Math.round(status.clock / 1e6)} MHz` : '', chart(history.cpu)),
      stat('memory', 'Memory', size(used).split(' ')[0], size(used).split(' ')[1], `of ${size(status.memory_total)}`, chart(history.memory)),
      stat('heat', 'Temperature', status.temperature ? (status.temperature / 1000).toFixed(1) : '—', '°C', problems.length ? sentence(problems.join(', ')) : before.length ? `Since the start: ${before.join(', ')}` : 'No problems', chart(history.heat.map((value) => value - 20), 65)),
      stat('card', 'microSD card', storage ? size(storage.size - storage.free).split(' ')[0] : '…', storage && size(storage.size - storage.free).split(' ')[1], storage && `of ${size(storage.size)}`, storage && bar(1 - storage.free / storage.size, [.85, .95])),
      card('System', null, body(pairs([
        ['Board', about?.model], ['Serial number', about && h('span', { class: 'mono' }, about.serial)],
        ['ZeroOS', about && `version ${about.version}`],
        ['Kernel and settings', trial.active ? badge(`new ${trial.subject} on trial`, 'warn') : badge('usual', 'good')],
        ['Running for', duration(status.uptime / 1000)], ['Last start', about && (about.restarted ? 'restarted' : 'plugged in')],
        ['Date and time', status.local || 'not known yet'], ['Firmware', about?.firmware?.split(' ')[0]],
      ]))),
      h('div', { class: 'grid' }, card('Network', null, body(pairs([
        ['Wi-Fi', link && h('span', {}, link.name, ' ', signalBars(link.signal))],
        ['Channel and security', link && `${link.channel}, ${link.security}`],
        ['Connected for', link && duration(link.seconds)],
        ['Name', network?.name], ['Address', network && `${network.address}/${network.prefix}`],
        ['Gateway', network?.gateway], ['MAC', link && h('span', { class: 'mono' }, link.mac)],
      ]))), card('Cores', null, body(h('div', { class: 'cores' }, (status.load ?? status.cores.map(() => 0)).map((share, i) =>
        h('div', {}, h('span', { class: 'muted' }, `Core ${i}`), bar(share), h('span', {}, percent(share)))))))),
    ].filter(Boolean));
    for (const element of content.lastChild.children) element.style.gridColumn = 'span 12';
  };
  view.onstatus = draw;
  draw();
  view.load(async () => { about = await board.json('about'); draw(); });
  view.load(async () => { storage = await board.json('storage'); draw(); });
}

function programs(view) {
  view.subtitle('What runs on the board');
  const send = (chosen) => attempt(async () => {
    const wrong = chosen.find(({ name }) => !/^[\w-]{1,32}\.elf$/i.test(name));
    if (wrong) throw new Error(`${wrong.name}: programs end in .elf, and only have letters, digits, - and _`);
    await upload('/programs', chosen);
    await refresh();
  });
  view.actions.append(button('Add program', 'plus', () => chooseFiles('.elf', true, send), 'primary'));
  const list = h('section', { class: 'card' }), tasks = h('div', {});
  const system = card('Tasks of the kernel', h('span', { class: 'muted small' }, 'They cannot be stopped'), tasks);
  const order = h('ol', { class: 'order' });
  const atStart = card('At the start', h('span', { class: 'muted small' }, 'One after another, in this order'), order);
  view.main.append(droppable(list, send), atStart, system);

  let last = null;
  const STATES = { running: 'good', held: 'warn', waiting: 'warn', stopping: 'warn' };
  const act = (action, name, done) => attempt(async () => { await board.json(action, name); await sleep(400); await refresh(); }, done);
  /** A program takes a moment to stop. */
  const stop = async (name) => {
    await board.json('stop', name);
    for (let i = 0; i < 50; i++) {
      await sleep(100);
      const program = (await board.json('programs')).programs.find((other) => other.name === name);
      if (!program || !['running', 'held', 'waiting', 'stopping'].includes(program.state) && !program.children) return;
    }
    throw new Error(`${name} does not stop`);
  };
  const isStartup = (program) => program.place !== null;
  const inOrder = (all) => all.filter(isStartup).sort((a, b) => a.place - b.place);
  const MAX_DELAY = 3600;
  /** What `order` shows, so that it only changes when there is something new. */
  let drawn = '';
  let saving = Promise.resolve();
  /** Changes one of the settings of the programs, once the previous change is saved. `change` gets the
   *  programs as they are then, and returns the new value and what to tell, or nothing. */
  const choose = (setting, change) => {
    saving = saving.then(() => attempt(async () => {
      try {
        const [items, done] = change((await board.json('programs')).programs) ?? [];
        if (!items) return;
        const text = decoder.decode(await board.ask('settings'));
        await board.ask('save-settings', [], utf8(setSetting(text, `programs.${setting}`, items.join(','))));
        toast(done);
      } finally {
        drawn = '';
        await refresh();
      }
    }));
  };
  const names = (programs) => programs.map(({ name }) => name);
  const setStartup = (name, isOn) => choose('startup', (all) => {
    const others = names(inOrder(all)).filter((other) => other !== name);
    return isOn ? [[...others, name], `${name} will start with the board${others.length ? ', after the others' : ''}`] : [others, `${name} will not start with the board`];
  });
  const move = (name, step) => choose('startup', (all) => {
    const list = names(inOrder(all)), from = list.indexOf(name), to = from + step;
    if (from < 0 || to < 0 || to >= list.length) return null;
    list.splice(to, 0, ...list.splice(from, 1));
    return [list, to ? `${name} will start after ${list[to - 1]}` : `${name} will be the first one to start`];
  });
  const setNeed = (need, what, name, isOn) => choose(need, (all) =>
    [names(all.filter((program) => program.name === name ? isOn : program[need])), isOn ? `${name} will wait for ${what} before starting` : `${name} will not wait for ${what}`]);
  const setDelay = (name, input) => {
    const delay = Math.min(MAX_DELAY, Math.max(0, Math.round(Number(input.value)) || 0));
    input.value = delay;
    choose('delay', (all) => {
      const delays = all.map((program) => program.name === name ? { name, delay } : program).filter((program) => program.delay);
      return [delays.map((program) => `${program.name}:${program.delay}`), delay ? `${name} will wait for ${delay} s before starting` : `${name} will start without a delay`];
    });
  };
  const needBox = (need, what, program) => h('label', {}, h('input', { type: 'checkbox', checked: program[need], 'aria-label': `${program.name} waits for ${what}`, onchange: (event) => setNeed(need, what, program.name, event.target.checked) }), `waits for ${what}`);
  const drawOrder = (all) => {
    const shape = JSON.stringify(all.map(({ name, place, network, time, delay }) => [name, place, network, time, delay]));
    const focused = order.contains(document.activeElement) ? document.activeElement : null;
    const isWriting = focused?.type === 'number' && !all.some(({ name, delay }) => focused.name === name && focused.value === String(delay));
    // Not under the hands of somebody who is using it.
    if (shape === drawn || isWriting || order.matches(':active')) return;
    drawn = shape;
    const programs = inOrder(all);
    atStart.classList.toggle('hidden', !programs.length);
    order.replaceChildren(...programs.map((program, i) => {
      const { name } = program;
      const arrow = (title, icon, step, isPossible) => {
        const arrow = iconButton(`${title} ${name}`, icon, () => move(name, step));
        arrow.disabled = !isPossible;
        return arrow;
      };
      return h('li', {}, h('span', { class: 'muted' }, i + 1), h('span', { class: 'name grow' }, name),
        h('div', { class: 'needs small muted' }, needBox('network', 'the network', program), needBox('time', 'the time', program),
          h('label', {}, 'delay', h('input', { type: 'number', name, min: 0, max: MAX_DELAY, value: program.delay, 'aria-label': `Seconds that ${name} waits`, onchange: (event) => setDelay(name, event.target) }), 's')),
        h('div', { class: 'row' }, arrow('Move up', 'up', -1, i > 0), arrow('Move down', 'down', 1, i < programs.length - 1)));
    }));
    if (focused) order.querySelector(`[aria-label="${focused.getAttribute('aria-label')}"]`)?.focus();
  };

  const refresh = async () => {
    const now = await board.json('programs');
    const elapsed = last && now.now > last.now ? (now.now - last.now) * 1000 : 0;
    const load = (kind, key, item) => {
      const before = last?.[kind].find((other) => other[key] === item[key]);
      return elapsed && before ? percent(Math.max(0, item.busy - before.busy) / elapsed) : '…';
    };
    list.replaceChildren(now.programs.length ? table(['Program', 'State', ['Processor', 'right wide-only'], ['Memory', 'right wide-only'], 'Starts with the board', ''], now.programs.map((program) => {
      const { name, state } = program;
      const isActive = ['running', 'held', 'waiting', 'stopping'].includes(state) || program.children > 0;
      const since = { running: `for ${duration(program.seconds)}`, held: `${duration(program.seconds)} so far`, idle: '' }[state] ?? `${duration(program.seconds)} ago`;
      const details = [since, state !== 'held' && program.end, program.failures && `failed ${program.failures} ${program.failures === 1 ? 'time' : 'times'}`, program.children && `with ${program.children} more`];
      return h('tr', {},
        h('td', {}, h('span', { class: 'name' }, name)),
        h('td', {}, badge(state === 'idle' ? 'not started' : state === 'waiting' ? 'starting again' : state === 'held' ? `waiting for ${program.end}` : state, STATES[state] ?? '', state === 'running'),
          h('div', { class: 'muted small' }, details.filter(Boolean).join(' · '))),
        h('td', { class: 'right wide-only' }, isActive ? load('programs', 'name', program) : '—'),
        h('td', { class: 'right wide-only' }, isActive ? size(program.memory) : '—'),
        h('td', {}, h('button', { class: 'switch', type: 'button', role: 'switch', 'aria-checked': isStartup(program), 'aria-label': `${name} starts with the board`, onclick: () => setStartup(name, !isStartup(program)) })),
        h('td', {}, h('div', { class: 'row end' }, isActive ? [
          iconButton('Restart', 'restart', () => attempt(async () => { await stop(name); await board.json('start', name); await sleep(300); await refresh(); }, `${name} has started again`)),
          iconButton('Stop', 'stop', () => attempt(async () => { await stop(name); await refresh(); }, `${name} has stopped`)),
        ] : [
          iconButton('Start', 'play', () => act('start', name, `${name} has started`)),
          iconButton('Remove', 'trash', async () => {
            if (await ask(`Remove ${name}?`, `The program is removed from the card${isStartup(program) ? ', and will not start with the board' : ''}. What it has saved stays.`, 'Remove', 'danger')) {
              attempt(async () => { await board.json('remove-program', name); await refresh(); }, `${name} has been removed`);
            }
          }, 'danger'),
        ])));
    })) : empty('There are no programs on the card.'));
    drawOrder(now.programs);
    tasks.replaceChildren(table([['', 'wide-only'], 'Task', 'State', ['Processor', 'right'], ['In total', 'right wide-only']], now.tasks.map((task) => h('tr', {},
      h('td', { class: 'muted wide-only' }, task.number), h('td', {}, h('span', { class: 'name' }, task.name), task.program && h('span', { class: 'muted' }, ` ${task.program}`)),
      h('td', {}, badge(task.state === 'running' ? `running on core ${task.core}` : task.state, task.state === 'running' ? 'good' : '')),
      h('td', { class: 'right' }, load('tasks', 'number', task)), h('td', { class: 'right muted wide-only' }, duration(task.busy / 1e6))))));
    last = now;
  };
  view.every(2000, refresh);
}

/* ---------- What is done at certain times ---------- */

const MONTHS = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December'];
const WEEKDAYS = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'];
const ACTIONS = { start: 'Start a program', stop: 'Stop a program', restart: 'Restart a program', reboot: 'Restart the board' };
/** Those that `readWhen` finds in an expression, and that can be chosen without knowing how to write it. */
const REPEATS = { minutes: 'Every few minutes', hours: 'Every few hours', day: 'Every day', week: 'On some days of the week', month: 'Once a month', other: 'Other (cron expression)' };
const MINUTE_STEPS = [1, 2, 5, 10, 15, 20, 30], HOUR_STEPS = [1, 2, 3, 4, 6, 8, 12];
const CRONTAB_START = '# minute hour day month weekday  start|stop|restart|reboot [program] [arguments]\n';

const two = (number) => String(number).padStart(2, '0');
const inWords = (words) => words.length > 1 ? `${words.slice(0, -1).join(', ')} and ${words.at(-1)}` : words.join('');
/** `seconds` are those that the clocks around the board show. */
function moment(seconds, now) {
  const date = new Date(seconds * 1000), day = Math.floor(seconds / 86400) - Math.floor(now / 86400);
  const name = { '-1': 'Yesterday', 0: 'Today', 1: 'Tomorrow' }[day]
    ?? `${WEEKDAYS[date.getUTCDay()].slice(0, 3)} ${date.getUTCDate()} ${MONTHS[date.getUTCMonth()].slice(0, 3)}${Math.abs(day) < 300 ? '' : ` ${date.getUTCFullYear()}`}`;
  return `${name}, ${two(date.getUTCHours())}:${two(date.getUTCMinutes())}`;
}
/** Finds out which of the usual repetitions an expression is. */
function readWhen(expression) {
  const names = { '@hourly': '0 * * * *', '@daily': '0 0 * * *', '@midnight': '0 0 * * *', '@weekly': '0 0 * * 0', '@monthly': '0 0 1 * *' };
  const [minute, hour, day, month, weekday] = (names[expression.toLowerCase()] ?? expression).toLowerCase().split(/\s+/);
  const other = { repeat: 'other', expression };
  const step = (field, steps) => field === '*' ? 1 : steps.find((step) => field === `*/${step}`);
  const isNumber = (field) => /^\d{1,2}$/.test(field ?? '');
  if (month !== '*') return other;
  if (hour === '*' && day === '*' && weekday === '*' && step(minute, MINUTE_STEPS)) return { repeat: 'minutes', step: step(minute, MINUTE_STEPS) };
  if (!isNumber(minute)) return other;
  if (day === '*' && weekday === '*' && step(hour, HOUR_STEPS)) return { repeat: 'hours', step: step(hour, HOUR_STEPS), minute: Number(minute) };
  if (!isNumber(hour)) return other;
  const time = `${two(hour)}:${two(minute)}`;
  if (weekday === '*') return day === '*' ? { repeat: 'day', time } : isNumber(day) ? { repeat: 'month', day: Number(day), time } : other;
  if (day !== '*') return other;
  const days = new Set();
  for (const part of weekday.split(',')) {
    const [first, last = first] = part.split('-').map((name) => /^[0-7]$/.test(name) ? Number(name) : WEEKDAYS.findIndex((day) => day.slice(0, 3).toLowerCase() === name));
    if (!(first >= 0 && last >= first)) return other;
    for (let day = first; day <= last; day++) days.add(day % 7);
  }
  return { repeat: 'week', days: [...days], time };
}
/** The other way round. */
function writeWhen({ repeat, step, minute, time, day, days, expression }) {
  const [hours, minutes] = (time ?? '0:0').split(':').map(Number);
  const every = step === 1 ? '*' : `*/${step}`;
  switch (repeat) {
    case 'minutes': return `${every} * * * *`;
    case 'hours': return `${minute} ${every} * * *`;
    case 'day': return `${minutes} ${hours} * * *`;
    case 'week': {
      const list = [...days].sort((a, b) => a - b).join(',');
      return `${minutes} ${hours} * * ${list === '1,2,3,4,5' ? '1-5' : list}`;
    }
    case 'month': return `${minutes} ${hours} ${day} * *`;
    default: return expression.trim().replace(/\s+/g, ' ');
  }
}
/** In plain words, or as it is if it is not a usual one. */
function describeWhen(expression) {
  const { repeat, step, minute, time, day, days } = readWhen(expression);
  switch (repeat) {
    case 'minutes': return step === 1 ? 'Every minute' : `Every ${step} minutes`;
    case 'hours': return `${step === 1 ? 'Every hour' : `Every ${step} hours`}, at minute ${minute}`;
    case 'day': return `Every day at ${time}`;
    case 'week': {
      const list = [...days].sort((a, b) => (a + 6) % 7 - (b + 6) % 7);
      if (list.length === 7) return `Every day at ${time}`;
      return `${list.join() === '1,2,3,4,5' ? 'Monday to Friday' : inWords(list.map((day) => WEEKDAYS[day]))} at ${time}`;
    }
    case 'month': return `Day ${day} of each month at ${time}`;
    default: return expression;
  }
}

function schedule(view) {
  view.subtitle('What the board does by itself at certain times');
  const holder = h('div', { class: 'stack' });
  let cron = null, isRaw = false, names = [];

  const save = async (text) => { await board.ask('save-cron', [], utf8(text)); };
  /** Changes a line of the file, or adds it. Without `line`, it is removed. */
  const change = async (job, line) => {
    const { text } = await board.json('cron');
    const lines = (text || CRONTAB_START).split('\n');
    if (job) {
      if (lines[job.number - 1] !== cron.text.split('\n')[job.number - 1]) throw new Error('The jobs have changed meanwhile: try again');
      if (line === undefined) lines.splice(job.number - 1, 1);
      else lines[job.number - 1] = line;
    } else {
      while (lines.length && !lines.at(-1).trim()) lines.pop();
      lines.push(line, '');
    }
    await save(lines.join('\n'));
  };
  const act = (action, done) => attempt(async () => { try { await action(); } finally { if (!isRaw) await refresh(); } }, done);

  const edit = async (job) => {
    const select = (options, value) => {
      const element = h('select', {}, options.map(([key, text]) => h('option', { value: key }, text)));
      element.value = value;
      return element;
    };
    const field = (label, input, hint) => h('label', { class: 'field' }, label, input, hint && h('span', { class: 'hint' }, hint));
    const old = job && !job.error ? job : null;
    const when = { step: 1, minute: 0, time: '08:00', day: 1, days: [1, 2, 3, 4, 5], ...(old ? readWhen(old.when) : { repeat: 'day' }) };
    const programs = [...new Set([...names, old?.program].filter(Boolean))];
    const repeat = select(Object.entries(REPEATS), when.repeat);
    const minuteStep = select(MINUTE_STEPS.map((step) => [step, step === 1 ? 'minute' : `${step} minutes`]), when.repeat === 'minutes' ? when.step : 5);
    const hourStep = select(HOUR_STEPS.map((step) => [step, step === 1 ? 'hour' : `${step} hours`]), when.repeat === 'hours' ? when.step : 1);
    const minute = h('input', { type: 'number', min: 0, max: 59, required: true, value: when.minute });
    const time = h('input', { type: 'time', required: true, value: when.time });
    const day = h('input', { type: 'number', min: 1, max: 31, required: true, value: when.day });
    const days = [1, 2, 3, 4, 5, 6, 0].map((day) => {
      const box = h('input', { type: 'checkbox', value: day });
      box.checked = when.days.includes(day);
      return h('label', { title: WEEKDAYS[day] }, box, h('span', {}, WEEKDAYS[day].slice(0, 3)));
    });
    const expression = h('input', { class: 'mono', required: true, autocomplete: 'off', spellcheck: 'false', value: old?.when ?? '0 8 * * *' });
    const action = select(Object.entries(ACTIONS), old?.action ?? (programs.length ? 'start' : 'reboot'));
    const program = select(programs.map((name) => [name, name]), old?.program || programs[0]);
    const args = h('input', { autocomplete: 'off', spellcheck: 'false', value: old?.arguments ?? '' });
    const preview = h('p', { class: 'preview small' });
    const result = () => writeWhen({
      repeat: repeat.value, step: Number(repeat.value === 'minutes' ? minuteStep.value : hourStep.value), minute: Number(minute.value), time: time.value,
      day: Number(day.value), days: days.map((label) => label.firstChild).filter((box) => box.checked).map((box) => Number(box.value)), expression: expression.value,
    });
    const dayField = h('div', { class: 'field' }, 'Days', h('div', { class: 'days' }, days));
    const timeField = field('At', time);
    const fields = {
      minutes: [field('Every', minuteStep)], hours: [field('Every', hourStep), field('At minute', minute)], day: [timeField], week: [dayField, timeField],
      month: [field('Day of the month', day, 'Months without that day are skipped.'), timeField],
      other: [field('Expression', expression, 'Minute, hour, day, month and weekday, as in Linux: */15 8-20 * * mon-fri')],
    };
    const whenFields = h('div', { class: 'form' }), whatFields = h('div', { class: 'form' });
    let count = 0;
    const check = async () => {
      const own = ++count;
      const show = (text, isBad = false) => { if (own === count) { preview.textContent = text; preview.classList.toggle('bad', isBad); } };
      if (repeat.value === 'week' && !days.some((label) => label.firstChild.checked)) return show('Choose some day.', true);
      await sleep(250);
      if (own !== count || !preview.isConnected) return;
      try {
        const times = await board.json('cron-times', result());
        const { now } = cron;
        show(times.length ? `Next: ${times.map((time) => moment(time, now)).join(' · ')}` : 'The board does not know the time yet.');
      } catch (error) { show(sentence(explain(error)), true); }
    };
    const draw = () => {
      // What had been chosen is where to start from to write it by hand.
      whenFields.replaceChildren(...fields[repeat.value]);
      const isProgram = action.value !== 'reboot';
      whatFields.replaceChildren(...[isProgram && field('Program', program), isProgram && action.value !== 'stop' && field('Arguments', args, 'Optional: a text for the program.')].filter(Boolean));
      check();
    };
    let chosen = repeat.value;
    repeat.addEventListener('change', () => {
      const now = repeat.value;
      if (now === 'other') { repeat.value = chosen; const text = result(); repeat.value = now; expression.value = text; }
      chosen = now;
      draw();
    });
    action.addEventListener('change', draw);
    whenFields.addEventListener('input', check);
    const answer = dialog({
      title: job ? 'Edit the job' : 'New job', accept: job ? 'Save' : 'Add', content: [field('When', repeat), whenFields, preview, field('What', action), whatFields],
      onsubmit: async () => {
        if (repeat.value === 'week' && !days.some((label) => label.firstChild.checked)) throw new Error('Choose some day.');
        if (action.value !== 'reboot' && !program.value) throw new Error('There are no programs on the card.');
        const words = [action.value, action.value !== 'reboot' && program.value, ['start', 'restart'].includes(action.value) && args.value.trim()];
        await change(job, `${old && !old.on ? '# ' : ''}${result()}  ${words.filter(Boolean).join(' ')}`);
      },
    });
    draw();
    if (await answer) { toast(job ? 'Job saved' : 'Job added'); view.load(refresh); }
  };

  const outcome = ({ last }) => !last ? '—' : [last.time === null ? 'Done' : moment(last.time, cron.now), last.error && h('div', {}, badge(last.error, 'warn'))];
  const draw = () => {
    if (isRaw) return;
    const { jobs, now } = cron;
    const add = button('Add job', 'plus', () => edit(null), 'primary');
    const whatOf = (job) => job.program ? `${sentence(job.action)} ${job.program}` : ACTIONS.reboot;
    const nextOf = (job) => !job.on ? 'Switched off' : job.next === null ? '—' : moment(job.next, now);
    holder.replaceChildren(...[now === null && h('div', { class: 'banner' }, 'The board does not know the time yet: nothing is done until the network tells it.'),
      h('section', { class: 'card' }, !jobs.length ? h('div', { class: 'empty' }, h('p', {}, 'There is nothing to do yet. A job starts or stops a program, or restarts the board, at the times that you choose.'), h('br'), add)
      : table([['', 'check'], 'When', ['What', 'wide-only'], ['Next time', 'wide-only'], ['Last time', 'wide-only'], ''], jobs.map((job) => h('tr', { class: job.on ? '' : 'off' },
        h('td', { class: 'check' }, h('button', { class: 'switch', type: 'button', role: 'switch', 'aria-checked': job.on, 'aria-label': `${job.line}: switched on`, disabled: Boolean(job.error), onclick: () => act(() => change(job, `${job.on ? '# ' : ''}${job.line}`)) })),
        job.error ? h('td', { colspan: 4 }, h('div', { class: 'mono' }, job.line), h('div', { class: 'wrong small' }, `Line ${job.number}: ${job.error}`)) : [
          h('td', {}, h('span', { class: 'name' }, describeWhen(job.when)), describeWhen(job.when) !== job.when && h('div', { class: 'muted mono wide-only' }, job.when),
            h('div', { class: 'narrow-only' }, whatOf(job)), h('div', { class: 'muted small narrow-only' }, nextOf(job))),
          h('td', { class: 'wide-only' }, h('span', { class: 'name' }, whatOf(job)), job.arguments && h('div', { class: 'muted mono' }, job.arguments),
            job.program && !names.some((name) => name.toLowerCase() === job.program.toLowerCase()) && h('div', {}, badge('not on the card', 'warn'))),
          h('td', { class: 'wide-only' }, nextOf(job)),
          h('td', { class: 'wide-only' }, outcome(job)),
        ],
        h('td', {}, h('div', { class: 'row end' }, !job.error && [
          iconButton('Do it now', 'play', () => job.action === 'reboot' ? restartBoard() : act(() => board.ask('run-job', [], utf8(job.line)), 'Done')),
          iconButton('Edit', 'edit', () => edit(job))],
          iconButton('Remove', 'trash', async () => {
            if (await ask('Remove this job?', job.error ? job.line : `${describeWhen(job.when)}: ${job.line.slice(job.when.length).trim()}`, 'Remove', 'danger')) act(() => change(job), 'Job removed');
          }, 'danger'))))))),
    ].filter(Boolean));
  };
  const refresh = async () => {
    const [answer, programs] = await Promise.all([board.json('cron'), board.json('programs')]);
    // A name with spaces could not be told from its arguments.
    [cron, names] = [answer, programs.programs.map(({ name }) => name).filter((name) => !/\s/.test(name))];
    draw();
  };
  const drawText = () => {
    const area = h('textarea', { rows: 22, spellcheck: 'false', 'aria-label': 'crontab.txt' });
    area.value = cron.text || CRONTAB_START;
    holder.replaceChildren(h('section', { class: 'card' }, body(h('p', { class: 'muted' }, 'crontab.txt, on the microSD card. Each line has when (minute, hour, day, month and weekday, as in Linux) and what to do. With a # in front, it is switched off.'), h('br'), area)));
  };
  const saving = button('Save', null, () => attempt(async () => {
    saving.disabled = true;
    try { await save(holder.querySelector('textarea').value); await refresh(); } finally { saving.disabled = false; }
  }, 'Jobs saved'), 'primary');
  const adding = button('Add job', 'plus', () => cron && edit(null), 'primary');
  const tab = (name, raw) => h('button', { type: 'button', role: 'tab', 'aria-selected': raw === isRaw, async onclick(event) {
    if (!cron || isRaw === raw) return;
    const tabs = event.currentTarget.parentElement.children;
    if (isRaw && holder.querySelector('textarea').value !== (cron.text || CRONTAB_START) && !await ask('Leave without saving?', 'What you have changed in the text is lost.', 'Leave', 'danger')) return;
    isRaw = raw;
    for (const other of tabs) other.setAttribute('aria-selected', String(other.textContent === name));
    saving.classList.toggle('hidden', !isRaw);
    adding.classList.toggle('hidden', isRaw);
    if (isRaw) drawText();
    else draw();
  } }, name);
  saving.classList.add('hidden');
  view.actions.append(h('div', { class: 'tabs', role: 'tablist' }, tab('Table', false), tab('Text', true)), adding, saving);
  view.main.append(holder);
  view.every(5000, async () => { if (!isRaw) await refresh(); });
}

/** Buttons for a directory of the card and those it is in. The root is an empty text. */
const pathButtons = (path, go) => [button('microSD', null, () => go('')), ...path.split('/').filter(Boolean).flatMap((name, i, names) =>
  [h('span', { class: 'muted' }, '/'), button(name, null, () => go(`/${names.slice(0, i + 1).join('/')}`))])];
const parentOf = (path) => path.slice(0, Math.max(0, path.lastIndexOf('/')));
const byName = (a, b) => a.name.localeCompare(b.name, undefined, { numeric: true });
const upRow = (path, go) => h('div', { class: 'row' }, h('span', { class: 'muted row' }, icon('up')),
  h('button', { class: 'link', type: 'button', onclick: () => go(parentOf(path)) }, 'Up one level'));

/** Lets somebody choose a directory where some entries of another one can be put. */
function folderChooser(from, entries, onchange = () => {}) {
  const crumbs = h('div', { class: 'crumbs' }), list = h('div', { class: 'folders' });
  const chooser = { path: null, content: [crumbs, list] };
  chooser.go = (path) => attempt(async () => {
    const all = await board.json('files', path || '/');
    const folders = all.filter((entry) => entry.directory
      // The kernel does not let anything be put in this one, and a folder does not fit in itself.
      && `${path}/${entry.name}` !== '/system' && !(path === from && entries.some(({ name }) => name === entry.name)));
    chooser.path = path;
    crumbs.replaceChildren(...pathButtons(path, chooser.go));
    list.replaceChildren(...(path ? [upRow(path, chooser.go)] : []), ...folders.sort(byName).map(({ name }) =>
      h('div', { class: 'row' }, h('span', { class: 'muted row' }, icon('files')), h('button', { class: 'link', type: 'button', onclick: () => chooser.go(`${path}/${name}`) }, name))),
      ...(folders.length ? [] : [h('span', { class: 'muted' }, 'There are no more folders here')]));
    onchange(path, namesOf(all));
  });
  return chooser;
}
/** The card does not tell capital letters apart. */
const namesOf = (entries) => new Set(entries.map(({ name }) => name.toLowerCase()));
/** Asks whether the files of a directory with these names can be replaced. */
const askToReplace = async (names) => !names.length || await ask(`Replace ${names.length === 1 ? names[0] : `${names.length} files`}?`,
  `The folder already has ${names.length === 1 ? 'something with this name' : `these names: ${names.join(', ')}`}. What is there now is lost.`, 'Replace', 'danger');
const inWhole = (entries) => entries.length === 1 ? entries[0].name : `${entries.length} items`;

/** Asks for a directory, and moves there some entries of another one. */
async function moveEntries(from, entries) {
  const what = inWhole(entries);
  const pending = [...entries];
  const chooser = folderChooser(from, entries);
  if (!await chooser.go(parentOf(from))) return;
  const onsubmit = async () => {
    const target = chooser.path;
    if (target === from) throw new Failure('refused', 'It is already in this folder: choose another one');
    const there = namesOf(await board.json('files', target || '/'));
    const repeated = pending.filter(({ name }) => there.has(name.toLowerCase()));
    if (!await askToReplace(repeated.map(({ name }) => name))) return false;
    while (pending.length) {
      const entry = pending[0];
      await board.json('rename', `${from}/${entry.name}`, `${target}/${entry.name}`, repeated.includes(entry) ? 'replace' : '');
      pending.shift();
    }
  };
  if (await dialog({ title: `Move ${what}`, accept: 'Move here', content: chooser.content, onsubmit })) toast(`${what} moved to ${chooser.path || 'microSD'}`);
}

/** A name that is not among some others: hello-copy.elf, hello-copy-2.elf… */
function freeName(name, others) {
  const dot = name.lastIndexOf('.'), end = dot > 0 ? dot : name.length;
  for (let i = 1; ; i++) {
    const other = `${name.slice(0, end)}-copy${i > 1 ? `-${i}` : ''}${name.slice(end)}`;
    if (!others.has(other.toLowerCase())) return other;
  }
}
/** Asks for a directory, and for a name if there is only one, and copies there some files of another one. */
async function copyFiles(from, files) {
  const what = inWhole(files);
  const input = files.length === 1 && h('input', { required: true, autocomplete: 'off', spellcheck: 'false' });
  let suggested = '';
  const chooser = folderChooser(from, files, (path, there) => {
    // Unless another one has been written.
    if (!input || input.value !== suggested) return;
    input.value = suggested = path === from ? freeName(files[0].name, there) : files[0].name;
  });
  if (!await chooser.go(from)) return;
  const onsubmit = async () => {
    const target = chooser.path, there = namesOf(await board.json('files', target || '/'));
    const copies = files.map((file) => {
      const name = input ? input.value.trim() : target === from ? freeName(file.name, there) : file.name;
      if (name.includes('/')) throw new Failure('refused', 'A name cannot have a /');
      if (target === from && name.toLowerCase() === file.name.toLowerCase()) throw new Failure('refused', 'It is the same file: choose another name or another folder');
      return { file, name, isRepeated: there.has(name.toLowerCase()) };
    });
    if (!await askToReplace(copies.filter(({ isRepeated }) => isRepeated).map(({ name }) => name))) return false;
    return { target, copies };
  };
  const field = input && h('label', { class: 'field' }, 'Name', input);
  const answer = await dialog({ title: `Copy ${what}`, accept: 'Copy here', content: [chooser.content, field || []], onsubmit });
  if (!answer) return;
  const { target, copies } = answer;
  const message = progress('', true);
  await attempt(async () => {
    try {
      for (const { file, name, isRepeated } of copies) {
        message.set(0); // those that come after a cancelled one are not copied
        message.label(`Copying ${file.name}`);
        await copyFile(`${from}/${file.name}`, `${target}/${name}`, file.size, isRepeated, message.set);
      }
    } finally { message.end(); }
  }, target === from && input ? `${what} copied as ${copies[0].name}` : `${what} copied to ${target || 'microSD'}`);
}

function files(view, start) {
  let path = start ?? '';
  const crumbs = h('div', { class: 'crumbs grow' }), list = h('div', {});
  const room = h('span', { class: 'muted small' });
  let chosen = [];
  const move = async (entries) => { await moveEntries(path, entries); refresh(); };
  const copy = async (entries) => { await copyFiles(path, entries); refresh(); };
  const moveChosen = button('Move', 'move', () => move(chosen), 'wide-only unseen');
  const copyChosen = button('Copy', 'copy', () => copy(chosen), 'wide-only unseen');
  const choose = (entries) => {
    chosen = entries;
    moveChosen.classList.toggle('unseen', !entries.length); // it keeps its place, so that the list does not move
    moveChosen.lastChild.textContent = `Move ${entries.length}`;
    copyChosen.classList.toggle('unseen', !entries.length || entries.some(({ directory }) => directory));
    copyChosen.lastChild.textContent = `Copy ${entries.length}`;
  };
  const send = async (sent) => { await upload(path, sent); refresh(); };
  view.subtitle('What is on the microSD card');
  view.actions.append(
    button('New folder', 'plus', async () => { if (await askText('New folder', 'Name', '', 'Create', (name) => board.json('mkdir', `${path}/${name}`))) refresh(); }),
    button('Upload', 'update', () => chooseFiles('', true, send), 'primary'));
  view.main.append(droppable(h('section', { class: 'card' }, h('header', {}, crumbs, copyChosen, moveChosen, room), list), send));

  const go = (to) => { path = to; window.history.replaceState(null, '', `#files${path}`); refresh(); };
  const edit = (entry) => attempt(async () => {
    const full = `${path}/${entry.name}`;
    const text = entry.size > WHOLE ? null : asText(await readFile(full));
    if (text === null) return void download(full, entry.size);
    const { area, element } = editor(entry.name, text, { readonly: entry.protected });
    if (entry.protected) {
      return void await dialog({ title: entry.name, isWide: true, accept: 'Download', content: [h('p', { class: 'muted' }, 'Protected: it can only be read.'), element], onsubmit: () => save(entry.name, utf8(text)) });
    }
    // Browsers change the ends of the lines.
    const ends = text.includes('\r\n') ? '\r\n' : '\n';
    if (await dialog({ title: entry.name, isWide: true, accept: 'Save', content: [element], onsubmit: () => writeFile(full, utf8(area.value.replace(/\r?\n/g, ends))) })) {
      toast(`${entry.name} saved`);
      refresh();
    }
  });

  let turn = 0;
  const refresh = () => attempt(async () => {
    const own = ++turn;
    const entries = await board.json('files', path || '/');
    if (own !== turn) return;
    crumbs.replaceChildren(...pathButtons(path, go));
    entries.sort((a, b) => b.directory - a.directory || byName(a, b));
    choose([]);
    const rows = entries.map((entry) => {
      const full = `${path}/${entry.name}`;
      return h('tr', {},
        h('td', { class: 'check wide-only' }, !entry.protected && h('input', { type: 'checkbox', 'aria-label': `Choose ${entry.name}`,
          onchange: (event) => choose(event.target.checked ? [...chosen, entry] : chosen.filter((other) => other !== entry)) })),
        h('td', {}, h('div', { class: 'row' }, h('span', { class: 'muted row' }, icon(entry.directory ? 'files' : 'file')),
          h('div', {}, h('button', { class: 'link', type: 'button', onclick: () => entry.directory ? go(full) : edit(entry) }, entry.name),
            !entry.directory && h('div', { class: 'muted small narrow-only' }, size(entry.size))),
          entry.protected && h('span', { class: 'muted row', title: 'The board needs it: it cannot be changed from here' }, icon('lock')))),
        h('td', { class: 'right wide-only' }, entry.directory ? '—' : size(entry.size)),
        h('td', { class: 'muted wide-only' }, entry.date.slice(0, 16) || '—'),
        h('td', {}, h('div', { class: 'row end' },
          !entry.directory && iconButton('Download', 'download', () => download(full, entry.size)),
          !entry.directory && iconButton('Copy', 'copy', () => copy([entry])),
          !entry.protected && iconButton('Rename', 'rename', async () => { if (await askText('Rename', 'New name', entry.name, 'Rename', (name) => board.json('rename', full, `${path}/${name}`))) refresh(); }),
          !entry.protected && iconButton('Move', 'move', () => move([entry])),
          !entry.protected && iconButton('Remove', 'trash', async () => {
            const text = entry.directory ? 'The folder is removed with everything it has.' : 'It cannot be undone.';
            if (await ask(`Remove ${entry.name}?`, text, 'Remove', 'danger') && await attempt(() => board.json('remove', full), `${entry.name} has been removed`)) refresh();
          }, 'danger'))));
    });
    if (path) rows.unshift(h('tr', {}, h('td', { class: 'check wide-only' }), h('td', { colspan: 4 }, upRow(path, go))));
    list.replaceChildren(table([['', 'check wide-only'], 'Name', ['Size', 'right wide-only'], ['Modified', 'wide-only'], ''], rows), ...(entries.length ? [] : [empty('This folder is empty. Drop files here to send them.')]));
    storage = await board.json('storage');
    room.textContent = `${size(storage.free)} free of ${size(storage.size)}`;
  });
  refresh();
}

function wifi(view) {
  view.subtitle('The network of the board and those nearby');
  const current = h('div', {}), list = h('div', {}), age = h('span', { class: 'muted small' });
  const scan = button('Scan', 'search', () => attempt(async () => { await board.json('networks', 'scan'); await refresh(); }), 'primary');
  view.actions.append(scan);
  view.main.append(card('Connection', null, body(current)), card('Networks nearby', age, list));
  view.onstatus = () => {
    const { wifi: link, network } = status;
    current.replaceChildren(link ? pairs([
      ['Network', link.name], ['Signal', h('span', {}, `${link.signal} dBm `, signalBars(link.signal))], ['Channel', link.channel], ['Security', link.security],
      ['Access point', h('span', { class: 'mono' }, link.access_point)], ['Connected for', duration(link.seconds)],
      ['Name of the board', network?.name], ['Address', network && `${network.address}/${network.prefix}`], ['Gateway', network?.gateway], ['Name server', network?.dns],
    ]) : 'Not connected');
  };
  if (status) view.onstatus();
  const use = async (network) => {
    const input = h('input', { type: 'password', required: true, minlength: 8, maxlength: 63, autocomplete: 'off' });
    let password = null;
    const isChosen = await dialog({ title: `Use ${network.name}`, accept: 'Next', content: [h('label', { class: 'field' }, 'Password of the network', input)], onsubmit: () => { password = input.value; } });
    if (!isChosen) return;
    await attempt(async () => {
      const old = decoder.decode(await board.ask('settings'));
      await saveSettings(old, setSetting(setSetting(old, 'wifi.ssid', network.name), 'wifi.password', password));
    });
    show();
  };
  const refresh = async () => {
    const result = await board.json('networks');
    scan.disabled = result.running;
    scan.replaceChildren(...(result.running ? [h('span', { class: 'spinner' }), 'Scanning…'] : [icon('search'), 'Scan']));
    age.textContent = result.error ? sentence(result.error) : result.age === null ? '' : `${duration(result.age)} ago`;
    const rows = result.networks.map((network) => h('tr', {},
      h('td', {}, h('div', { class: 'row' }, signalBars(network.signal), h('span', { class: network.name ? 'name' : 'muted' }, network.name || 'hidden name'),
        status?.wifi?.access_point === network.access_point && badge('connected', 'good'))),
      h('td', { class: 'right wide-only nowrap' }, `${network.signal} dBm`), h('td', { class: 'right wide-only' }, network.channel),
      h('td', {}, network.security), h('td', { class: 'mono muted wide-only' }, network.access_point),
      h('td', { class: 'right' }, network.name && network.security === 'WPA2/3' && network.name !== status?.wifi?.name && button('Use', null, () => use(network)))));
    list.replaceChildren(rows.length ? table(['Network', ['Signal', 'right wide-only'], ['Channel', 'right wide-only'], 'Security', ['Access point', 'wide-only'], ''], rows)
      : empty(result.running ? 'Listening to every channel…' : result.age === null ? 'Press “Scan” to look for networks. It does not cut the connection.' : 'There are no networks.'));
  };
  view.every(1000, refresh);
}

function settings(view) {
  view.subtitle('settings.txt, on the microSD card');
  const holder = h('div', {});
  let old = null, text = '', isRaw = false;
  const inputs = new Map();
  const collect = () => {
    if (isRaw) { text = holder.querySelector('textarea').value; return; }
    for (const [field, input] of inputs) {
      const value = input.value.trim();
      const before = getSetting(text, field.name);
      // An empty line means something only in some of them.
      if (value || field.canBeEmpty && before !== null) text = setSetting(text, field.name, value);
      else if (before) text = setSetting(text, field.name, null);
    }
  };
  const draw = () => {
    inputs.clear();
    if (isRaw) {
      const area = h('textarea', { rows: 28, spellcheck: 'false', 'aria-label': 'settings.txt' });
      area.value = text;
      holder.replaceChildren(h('section', { class: 'card' }, body(h('p', { class: 'muted' }, 'It has the passwords and the key: be careful with who sees the screen.'), h('br'), area)));
      return;
    }
    const onsubmit = (event) => { event.preventDefault(); saving.click(); };
    holder.replaceChildren(h('div', { class: 'grid' }, SETTINGS.map(({ title, note, fields }) => card(title, note && h('span', { class: 'muted small' }, note), body(h('form', { class: 'form', novalidate: true, onsubmit }, fields.map((field) => {
      const input = h('input', { type: field.isSecret ? 'password' : 'text', value: getSetting(text, field.name) ?? '', autocomplete: field.isSecret ? 'new-password' : 'off', spellcheck: 'false' });
      inputs.set(field, input);
      const eye = field.isSecret && iconButton('Show or hide', 'eye', () => { input.type = input.type === 'password' ? 'text' : 'password'; });
      const isAll = field.name === 'programs.startup' && getSetting(text, field.name) === null;
      return h('label', { class: 'field' }, field.label, eye ? h('span', { class: 'secret' }, input, eye) : input,
        field.hint && h('span', { class: 'hint' }, isAll ? 'Not chosen: all of them start.' : field.hint));
    })))))));
  };
  const tab = (name, raw) => h('button', { type: 'button', role: 'tab', 'aria-selected': raw === isRaw, onclick(event) {
    if (old === null || isRaw === raw) return;
    collect();
    isRaw = raw;
    for (const other of event.currentTarget.parentElement.children) other.setAttribute('aria-selected', other === event.currentTarget);
    draw();
  } }, name);
  const saving = button('Save', null, () => attempt(async () => {
    if (old === null) return;
    collect();
    saving.disabled = true;
    try { if (await saveSettings(old, text)) load(); } finally { saving.disabled = false; }
  }), 'primary');
  const load = () => attempt(async () => { old = text = decoder.decode(await board.ask('settings')); draw(); });
  view.actions.append(h('div', { class: 'tabs', role: 'tablist' }, tab('Form', false), tab('Text', true)), saving);
  view.main.append(holder);
  load();
}

function update(view) {
  view.subtitle('The kernel and the programs');
  const state = h('div', {});
  const list = h('div', {});
  const send = async (chosen) => {
    const kernel = chosen.find(({ name }) => /\.img$/i.test(name));
    const own = chosen.filter(({ name }) => /^[\w-]{1,32}\.elf$/i.test(name));
    if (!kernel && !own.length) return toast('Choose kernel8.img, programs that end in .elf, or both', 'bad');
    const what = [kernel && `the kernel (${size(kernel.size)})`, own.length && `${own.length} ${own.length === 1 ? 'program' : 'programs'}`].filter(Boolean).join(' and ');
    if (!await ask('Update the board?', `This installs ${what}. ${kernel ? 'The board restarts to try out the new kernel and, if this page cannot connect again, goes back to the previous one after 3 minutes.' : 'Those that are running start again.'}`, 'Update')) return;
    await attempt(async () => {
      if (kernel) {
        if (kernel.size > WHOLE) throw new Error('A kernel cannot take up more than 1 MiB');
        const message = progress('Sending the kernel');
        message.set(.4);
        let answer;
        try { answer = JSON.parse(decoder.decode(await board.ask('install', [], new Uint8Array(await kernel.arrayBuffer())))); } finally { message.end(); }
        if (answer.new) await waitForTrial('kernel');
        toast(answer.new ? 'The new kernel works, and is now the usual one' : 'The board already had this kernel');
      }
      if (own.length && await upload('/programs', own)) {
        const { programs: all } = await board.json('programs');
        for (const { name, state: how } of all) {
          if (how !== 'running' || !own.some((file) => file.name.toLowerCase() === `${name}.elf`.toLowerCase())) continue;
          await board.json('stop', name);
          for (let i = 0; i < 30 && !await board.json('start', name).then(() => true, () => false); i++) await sleep(200);
        }
      }
    });
    show();
  };
  const zone = droppable(h('div', { class: 'drop' }, icon('update'), h('strong', {}, 'Drop kernel8.img and programs here'),
    h('span', {}, '“make” leaves them in build/, build/programs/ and build/examples/'), button('Choose files', null, () => chooseFiles('.img,.elf', true, send), 'primary')), send);
  view.main.append(card('Install', null, body(zone)), h('div', { class: 'grid' }, card('Kernel', null, body(state)), card('How it works', null, body(list))));
  list.append(h('p', { class: 'muted' }, 'The card has room for two kernels. The new one takes the place of the one that is not used, and the board tries it out only once. If it hangs, fails or cannot be reached, the board goes back to the previous one by itself. The firmware of the Raspberry Pi has to be copied to the card by hand.'));
  view.onstatus = () => state.replaceChildren(pairs([
    ['Version', about?.version], ['State', status.trial.active ? badge(`new ${status.trial.subject} on trial`, 'warn') : badge('usual', 'good')],
    ['Last error', status.trial.error || 'none'],
  ]));
  view.load(async () => { about ??= await board.json('about'); if (status) view.onstatus(); });
}

const plural = (count, what) => `${count} ${what}${count === 1 ? '' : 's'}`;

/** Those that write in the log and are not programs. */
const SYSTEM_ORIGINS = {
  admin: 'Administration', card: 'microSD card', cron: 'Schedule', kernel: 'Fatal errors', log: 'Log', net: 'Network', programs: 'Programs, in general',
  screen: 'Screen', start: 'Start', time: 'Time', trial: 'Trials', update: 'Updates', wifi: 'Wi-Fi',
};
const LEVELS = { ERROR: 'bad', FATAL: 'bad', WARN: 'warn', detail: 'detail' };

/** Parts of a line of the log. Those of older versions have none, only the text. */
function logLine(line) {
  if (/^\d{4}-\d\d-\d\d$/.test(line)) return { day: line };
  const [, time, mark, origin, rest] = /^([ \d:.]{12}) (.{6}) ([^\s|]+)(.*)$/.exec(line) ?? [];
  if (!origin) return { text: line };
  const isProgram = /^ *\|/.test(rest);
  // The names fill 8 characters.
  const text = isProgram ? rest.replace(/^ *\| ?/, '') : rest.slice(Math.max(1, 9 - origin.length));
  // As on the screen: green, or yellow if something is not as it should be.
  const isReady = origin === 'start' && !isProgram && text.startsWith('ready in ');
  const ready = isReady && (/^ready in [\d.]+ s:/.test(text) ? 'good' : 'flawed');
  return { time, origin, isProgram, text, level: LEVELS[mark.trim()] || ready || '', label: mark.trim() };
}

/** A line as the page shows it. `wanted`: what is being looked for, in lower case. */
function logElement(line, wanted = '') {
  if (line.day) return h('div', { class: 'day' }, line.day);
  const at = wanted ? line.text.toLowerCase().indexOf(wanted) : -1;
  const content = at < 0 ? [line.text] : [line.text.slice(0, at), h('mark', {}, line.text.slice(at, at + wanted.length)), line.text.slice(at + wanted.length)];
  if (!line.origin) return h('div', { class: 'line plain' }, content);
  const label = { ERROR: 'error', FATAL: 'fatal', WARN: 'warning' }[line.label];
  return h('div', { class: `line ${line.isProgram ? 'program' : line.level}` }, h('span', { class: 'time' }, line.time), h('span', { class: 'origin', title: line.origin }, line.origin),
    h('span', { class: 'text' }, label && h('b', {}, label), content));
}

const isPressed = (element) => element.getAttribute('aria-pressed') === 'true';

/** A button that stays pressed. */
function toggle(text, onchange) {
  const element = button(text, null, () => { element.setAttribute('aria-pressed', !isPressed(element)); onchange(isPressed(element)); }, 'toggle');
  element.setAttribute('aria-pressed', 'false');
  return element;
}

/** An exact copy of what the screen of the board shows, with its own font. */
function screenCopy() {
  // Twice as large, so that it stays sharp when the browser fits it to the page.
  const SCALE = 2, GLYPH = [8, 16];
  const canvas = h('canvas', { class: 'screen', role: 'img', 'aria-label': 'Screen of the board' });
  let font = null, position = 0;
  const draw = (answer) => {
    const start = answer.indexOf(10) + 1;
    const [now, columns, rows, ...colors] = decoder.decode(answer.subarray(0, start)).trim().split(' ');
    position = Number(now);
    const [width, height] = [columns * GLYPH[0], rows * GLYPH[1]];
    const image = new ImageData(width, height), pixels = new Uint32Array(image.data.buffer).fill(0xff000000);
    // From RGB to ABGR.
    const inks = colors.map((color) => (0xff000000 | parseInt(color.slice(4) + color.slice(2, 4) + color.slice(0, 2), 16)) >>> 0);
    for (let cell = 0; cell < columns * rows; cell++) {
      const glyph = answer[start + cell * 2] * GLYPH[1], ink = inks[answer[start + cell * 2 + 1]];
      const left = Math.floor(cell / columns) * GLYPH[1] * width + cell % columns * GLYPH[0];
      for (let y = 0; y < GLYPH[1]; y++) for (let x = 0; x < GLYPH[0]; x++) if (font[glyph + y] & 0x80 >> x) pixels[left + y * width + x] = ink;
    }
    if (canvas.width !== width * SCALE) [canvas.width, canvas.height] = [width * SCALE, height * SCALE];
    const small = h('canvas', { width, height });
    small.getContext('2d').putImageData(image, 0, 0);
    const context = canvas.getContext('2d');
    context.imageSmoothingEnabled = false;
    context.drawImage(small, 0, 0, canvas.width, canvas.height);
  };
  return { canvas, async read() {
    font ??= await board.ask('font');
    const answer = await board.ask('screen', [position]);
    if (answer.length) draw(answer);
  } };
}

/** The messages as they come out, like the screen of the board. */
function terminal(view) {
  const MAX_LINES = 3000;
  view.subtitle('What the board says, as it comes out');
  const output = h('div', { class: 'console live brief', tabindex: 0, role: 'log', 'aria-label': 'Messages' });
  const toEnd = button('Latest messages', 'down', () => { output.scrollTop = output.scrollHeight; }, 'primary latest hidden');
  let position = null, day = null, isAtEnd = true, unfinished = '', last = null;
  const follow = () => { if (isAtEnd) output.scrollTop = output.scrollHeight; toEnd.classList.toggle('hidden', isAtEnd); };
  output.addEventListener('scroll', () => {
    isAtEnd = output.scrollHeight - output.scrollTop - output.clientHeight < 40;
    toEnd.classList.toggle('hidden', isAtEnd);
  });
  new ResizeObserver(follow).observe(output);

  const add = (more) => {
    const lines = (unfinished + more).split('\n');
    // It is written again, now with the rest.
    if (unfinished) last?.remove();
    unfinished = lines.pop();
    const elements = [];
    for (const text of unfinished ? [...lines, unfinished] : lines) {
      const line = logLine(text);
      // Each answer starts with its day.
      if (line.day && line.day === day) continue;
      day = line.day ?? day;
      elements.push(logElement(line));
    }
    last = elements.at(-1) ?? null;
    output.append(...elements);
    // Whoever is reading the old ones keeps them.
    while (isAtEnd && output.childElementCount > MAX_LINES) output.firstChild.remove();
    follow();
  };
  const note = (text) => { unfinished = ''; output.append(h('div', { class: 'day' }, text)); };
  /** The first line of the answer has the next position and how many bytes are lost. */
  const read = async () => {
    for (;;) {
      const isFirst = position === null;
      const answer = decoder.decode(await board.ask('messages', [position ?? 0]));
      if (view.isOver) return;
      const end = answer.indexOf('\n');
      const [next, lost] = answer.slice(0, end).split(' ').map(Number);
      if (!isFirst && next < position) {
        note('The board has restarted');
        [position, day] = [null, null];
        continue;
      }
      if (lost && !isFirst) note(`${size(lost)} lost`);
      position = next;
      if (end + 1 === answer.length) return;
      add(answer.slice(end + 1));
    }
  };
  const copy = screenCopy();
  copy.canvas.classList.add('hidden');
  const details = toggle('Details', (isOn) => { output.classList.toggle('brief', !isOn); follow(); });
  const clear = button('Clear', null, () => { output.replaceChildren(); [unfinished, last, isAtEnd] = ['', null, true]; follow(); });
  const screen = toggle('Screen', async (isOn) => {
    if (isOn && !await attempt(copy.read)) return screen.setAttribute('aria-pressed', 'false');
    copy.canvas.classList.toggle('hidden', !isOn);
    for (const element of [output, details, clear]) element.classList.toggle('hidden', isOn);
    follow();
    if (isOn) toEnd.classList.add('hidden');
  });
  view.actions.append(details, clear, screen);
  if (document.fullscreenEnabled) view.actions.append(button('Full screen', 'full', () => attempt(() => (isPressed(screen) ? copy.canvas : output).requestFullscreen())));
  view.main.append(h('section', { class: 'card terminal' }, output, copy.canvas, toEnd));
  view.every(300, () => isPressed(screen) ? copy.read() : read());
}

function logs(view) {
  view.subtitle('The messages of each start, saved on the card');
  const output = h('div', { class: 'console', tabindex: 0 });
  const filter = h('input', { type: 'search', placeholder: 'Filter', 'aria-label': 'Filter', oninput: () => draw() });
  const from = h('select', { 'aria-label': 'Who writes', onchange: () => draw() }, h('option', { value: '' }, 'Everybody'));
  const onlyProblems = toggle('Only problems', () => draw()), withDetails = toggle('Details', () => draw());
  const list = h('aside', {});
  let text = '', chosen = null;

  /** The names in the messages, to choose one. */
  const fillFrom = (lines) => {
    const names = [...new Set(lines.map(({ origin }) => origin).filter(Boolean))].sort();
    if (from.value && from.value !== '|' && !names.includes(from.value)) names.push(from.value);
    if (from.dataset.names === names.join(' ')) return;
    from.dataset.names = names.join(' ');
    const old = from.value;
    const option = (value, name) => h('option', { value }, name);
    const others = names.filter((name) => !SYSTEM_ORIGINS[name]);
    from.replaceChildren(option('', 'Everybody'), option('|', 'What the programs write'),
      h('optgroup', { label: 'System' }, names.filter((name) => SYSTEM_ORIGINS[name]).map((name) => option(name, SYSTEM_ORIGINS[name]))),
      others.length ? h('optgroup', { label: 'Programs' }, others.map((name) => option(name, name))) : '');
    from.value = old;
  };
  const draw = () => {
    const wanted = filter.value.toLowerCase(), who = from.value;
    const isOnlyProblems = isPressed(onlyProblems), hasDetails = isPressed(withDetails);
    // The first line only has the number.
    const lines = text.replace(/^log \d+\n/, '').replace(/\n$/, '').split('\n').map(logLine);
    fillFrom(lines);
    const isWanted = (line) => (hasDetails || line.level !== 'detail') && (!isOnlyProblems || line.level === 'bad' || line.level === 'warn')
      && (!who || (who === '|' ? line.isProgram : line.origin === who))
      && (!wanted || `${line.time ?? ''} ${line.label ?? ''} ${line.origin ?? ''} ${line.text}`.toLowerCase().includes(wanted));
    const shown = [];
    let day = null;
    for (const line of lines) {
      if (line.day) { day = line; continue; }
      if (!isWanted(line)) continue;
      // Only the days that have something.
      if (day) shown.push(logElement(day));
      day = null;
      shown.push(logElement(line, wanted));
    }
    output.replaceChildren(...shown.length ? shown : [h('div', { class: 'time' }, text ? 'There is nothing like that here' : '')]);
  };
  const choose = (number) => attempt(async () => {
    chosen = number;
    for (const item of list.children) mark(item, item.dataset.number === String(number));
    const content = decoder.decode(await board.ask('log', [number]));
    if (chosen !== number) return;
    text = content;
    draw();
    output.scrollTop = output.scrollHeight;
  });
  view.actions.append(button('Download', 'download', () => { if (text) save(`log-${String(chosen).padStart(4, '0')}.txt`, utf8(text)); }));
  view.main.append(h('section', { class: 'card' }, h('header', { class: 'log-tools' }, h('h2', { class: 'grow' }, 'Messages'), onlyProblems, withDetails, from, filter), h('div', { class: 'logs' }, list, output)));
  view.load(async () => {
    const all = (await board.json('logs')).reverse();
    list.replaceChildren(...all.map(({ number, size: bytes, date, errors, warnings }, i) => {
      const element = h('button', { type: 'button', onclick: () => choose(number) }, h('span', { class: 'grow' }, `Log ${number}${i ? '' : ', the current one'}`, h('span', { class: 'muted small' }, date || size(bytes))),
        errors ? h('span', { class: 'badge bad', title: plural(errors, 'error') }, errors) : '', warnings ? h('span', { class: 'badge warn', title: plural(warnings, 'warning') }, warnings) : '');
      element.dataset.number = number;
      return element;
    }));
    if (all.length) await choose(all[0].number);
    else output.replaceChildren(h('div', { class: 'time' }, 'The board is not saving any log'));
  });
}

/* ---------- The page itself ---------- */

let view = null;
let shell = null;

function closeView() {
  for (const timer of view?.timers ?? []) clearInterval(timer);
  if (view) view.isOver = true;
}

function show() {
  if (!board.session) return;
  if (!shell) buildShell();
  closeView();
  const [name, ...rest] = decodeURIComponent(location.hash.slice(1)).split('/');
  const chosen = VIEWS[name] ? name : 'overview';
  const { title, build } = VIEWS[chosen];
  const main = h('main', {}), actions = h('div', { class: 'actions' }), subtitle = h('p', { class: 'muted' });
  main.append(
    h('div', { class: 'top' }, h('button', { class: 'menu plain', type: 'button', 'aria-label': 'Menu', onclick: (event) => { event.stopPropagation(); shell.side.classList.toggle('open'); } }, icon('menu')),
      h('div', {}, h('h1', {}, title), subtitle), actions),
    h('div', { class: 'banner bad hidden', id: 'offline' }, 'The board does not answer. Trying again…'),
    h('div', { class: 'banner hidden', id: 'trial' }));
  const own = view = {
    main, actions, timers: [], isOver: false, onstatus: null,
    subtitle: (text) => { subtitle.textContent = text; },
    /** Runs something for the view, which may be over when it ends. */
    load: (action) => action().catch((error) => own.isOver || report(error)),
    every(ms, action) {
      let isRunning = false;
      const run = async () => {
        if (isRunning || own.isOver || board.isLeaving || document.hidden) return;
        isRunning = true;
        try { await action(); } catch (error) { if (!own.isOver) report(error, true); } finally { isRunning = false; }
      };
      own.timers.push(setInterval(run, ms));
      run();
    },
  };
  for (const [other, link] of shell.links) mark(link, other === chosen);
  shell.side.classList.remove('open');
  shell.holder.replaceChildren(main);
  document.title = `${title} · ZeroOS`;
  build(own, rest.length ? `/${rest.join('/')}`.replace(/\/$/, '') : undefined);
  own.every(2000, async () => {
    await refreshStatus();
    document.getElementById('offline')?.classList.add('hidden');
    if (own.isOver) return;
    showTrial();
    own.onstatus?.();
  });
}

/** `isRepeated`: it will be tried again soon. */
function report(error, isRepeated = false) {
  if (board.isLeaving) return;
  if (error.kind === 'signed-out' || error.kind === 'rejected') return showLogin(explain(error));
  if (error.kind === 'offline') return void document.getElementById('offline')?.classList.remove('hidden');
  if (!isRepeated) toast(explain(error), 'bad');
  else console.warn(error);
}

/** If somebody else is trying something out, or this page has moved. */
function showTrial() {
  const banner = document.getElementById('trial');
  if (!banner) return;
  const { active, subject, seconds } = status.trial;
  banner.classList.toggle('hidden', !active);
  if (active) {
    banner.replaceChildren(h('span', { class: 'grow' }, `The new ${subject} on trial: the board goes back to the previous one in ${duration(seconds)}.`),
      button('Keep', null, () => attempt(async () => { await board.json('confirm'); await refreshStatus(); showTrial(); }, `The new ${subject} ${subject === 'settings' ? 'are' : 'is'} now the usual one`), 'primary'));
  }
}

function buildShell() {
  const links = new Map(Object.entries(VIEWS).map(([name, { title, icon: picture }]) => [name, h('a', { href: `#${name}` }, icon(picture), title)]));
  const side = h('aside', { class: 'side' }, h('div', { class: 'brand' }, h('img', { src: '/icon.svg', alt: '' }), 'ZeroOS'), h('nav', {}, [...links.values()]),
    h('footer', {}, button('Theme', 'theme', () => setTheme(document.documentElement.dataset.theme === 'dark' ? 'light' : 'dark')),
      button('Restart', 'restart', restartBoard), button('Turn off', 'power', powerOff),
      button('Sign out', 'leave', async () => { await board.ask('logout').catch(() => {}); showLogin(); })));
  const holder = h('div', {});
  holder.addEventListener('click', () => side.classList.remove('open'));
  shell = { side, holder, links };
  document.getElementById('app').replaceChildren(h('div', { class: 'shell' }, side, holder));
}

function showLogin(message = '') {
  closeView();
  view = shell = null;
  board.forget();
  document.title = 'ZeroOS';
  const user = h('input', { name: 'username', autocomplete: 'username', required: true, autocapitalize: 'none', spellcheck: 'false' });
  const password = h('input', { name: 'password', type: 'password', autocomplete: 'current-password', required: true });
  const problem = h('p', { class: `banner bad ${message ? '' : 'hidden'}` }, message);
  const enter = h('button', { class: 'primary', type: 'submit' }, 'Sign in');
  document.getElementById('app').replaceChildren(h('div', { class: 'login' }, h('form', {
    async onsubmit(event) {
      event.preventDefault();
      enter.disabled = true;
      enter.replaceChildren(h('span', { class: 'spinner' }), 'Signing in…');
      try {
        await board.signInWith(user.value.trim(), password.value);
        show();
      } catch (error) {
        problem.textContent = explain(error);
        problem.classList.remove('hidden');
        enter.disabled = false;
        enter.replaceChildren('Sign in');
        password.select();
      }
    },
  }, h('header', {}, h('img', { src: '/icon.svg', alt: '' }), h('h1', {}, 'ZeroOS'), h('p', { class: 'muted' }, 'Manage your board')),
    h('label', { class: 'field' }, 'User', user), h('label', { class: 'field' }, 'Password', password), problem, enter)));
  user.focus();
}

function setTheme(theme) {
  document.documentElement.dataset.theme = theme;
  localStorage.setItem('theme', theme);
}

document.documentElement.dataset.theme = localStorage.getItem('theme') ?? (matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light');
window.addEventListener('hashchange', show);
(async () => {
  const saved = sessionStorage.getItem('identity');
  if (!saved) return showLogin();
  try {
    await board.signIn(JSON.parse(saved));
    show();
  } catch (error) {
    showLogin(error.kind === 'rejected' ? '' : explain(error));
  }
})();
