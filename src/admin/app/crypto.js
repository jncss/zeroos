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

/* ---------- X25519, for the same reason: both ends get the same key, and nobody else ---------- */

const PRIME = 2n ** 255n - 19n;
const modulo = (number) => { const rest = number % PRIME; return rest < 0n ? rest + PRIME : rest; };
// The lowest byte comes first.
const toNumber = (bytes) => BigInt('0x' + hex(bytes.slice().reverse()));
const fromNumber = (number) => fromHex(number.toString(16).padStart(64, '0')).reverse();

function multiplyPoint(secret, point) {
  const bytes = secret.slice();
  bytes[0] &= 0xF8;
  bytes[31] = bytes[31] & 0x7F | 0x40;
  const factor = toNumber(bytes), x1 = toNumber(point) & 2n ** 255n - 1n;
  let x2 = 1n, z2 = 0n, x3 = x1, z3 = 1n;
  for (let i = 254n; i >= 0n; i--) {
    const isOne = factor >> i & 1n;
    if (isOne) [x2, z2, x3, z3] = [x3, z3, x2, z2];
    const sum = x2 + z2, difference = x2 - z2;
    const sum2 = modulo(sum * sum), difference2 = modulo(difference * difference), change = sum2 - difference2;
    const a = modulo((x3 - z3) * sum), b = modulo((x3 + z3) * difference);
    x3 = modulo((a + b) ** 2n);
    z3 = modulo(x1 * modulo((a - b) ** 2n));
    x2 = modulo(sum2 * difference2);
    z2 = modulo(change * (sum2 + 121665n * change));
    if (isOne) [x2, z2, x3, z3] = [x3, z3, x2, z2];
  }
  // Dividing is the same as raising to the modulus minus two.
  let inverse = 1n;
  for (let i = 254n; i >= 0n; i--) {
    inverse = modulo(inverse * inverse);
    if (PRIME - 2n >> i & 1n) inverse = modulo(inverse * z2);
  }
  return fromNumber(modulo(x2 * inverse));
}
const publicKey = (secret) => multiplyPoint(secret, Uint8Array.of(9, ...new Uint8Array(31)));
const sharedKey = (secret, other) => multiplyPoint(secret, other);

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
