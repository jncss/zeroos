/* ---------- Talking to the board ---------- */

class Failure extends Error {
  constructor(kind, message) { super(message); this.kind = kind; }
}
const explain = (error) => error instanceof Error ? error.message : String(error);

async function request(path, options = {}, limit = 15000) {
  try {
    const answer = await fetch(path, { cache: 'no-store', signal: AbortSignal.timeout(limit), ...options });
    const start = performance.now();
    const content = new Uint8Array(await answer.arrayBuffer());
    return { code: answer.status, headers: answer.headers, content, time: performance.now() - start };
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
    const { nonce, start, key: boardKey } = await this.hello();
    if (!boardKey) throw new Failure('error', 'This page is from another version of ZeroOS: reload it');
    // See src/admin/agreement.rs, which is the other end.
    const secret = crypto.getRandomValues(new Uint8Array(32));
    const own = publicKey(secret);
    const shared = sharedKey(secret, fromHex(boardKey));
    const key = hmac(fromHex(identity.key), utf8('exchange\n'), fromHex(nonce), fromHex(boardKey), own, shared);
    const proof = hmac(key, utf8(`login\n${identity.user}`));
    const body = [identity.user, nonce, hex(own), hex(proof)].join('\n');
    const { code, content } = await request('/api/login', { method: 'POST', body });
    const text = decoder.decode(content);
    if (code !== 200) throw new Failure(code === 403 ? 'rejected' : 'error', sentence(text));
    const answer = JSON.parse(text);
    if (hex(hmac(key, utf8('board'))) !== answer.proof) {
      throw new Failure('error', 'This is not the board: somebody is answering in its place');
    }
    this.session = {
      number: answer.session,
      sign: hmacKey(hmac(key, utf8('signature'))),
      mask: hmac(key, utf8('encryption')),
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
  async ask(action, parameters, content, limit) { return (await this.exchange(action, parameters, content, limit)).content; },

  /** The same, with the time that the answer has taken to arrive. `limit` is for everything. Both are in milliseconds. */
  async exchange(action, parameters = [], content = new Uint8Array(0), limit = 60000, isRetry = false) {
    const session = this.session;
    if (!session) throw new Failure('signed-out', 'You have to sign in');
    const count = ++session.count;
    const body = concat(utf8(parameters.join('\t') + '\n'), content);
    applyMask(session.mask, 0, count, body);
    const signature = hex(session.sign(utf8(`request\n${action}\n${count}\n`), body));
    const headers = { 'X-Session': session.number, 'X-Count': count, 'X-Signature': signature };
    const answer = await request(`/api/${action}`, { method: 'POST', headers, body }, limit);
    if (answer.code === 401 && !isRetry && this.identity) {
      // The board has restarted, or the session has not been used for some time.
      if (this.session === session) await this.signInAgain();
      return this.exchange(action, parameters, content, limit, true);
    }
    if (answer.code === 401) throw new Failure('signed-out', 'The session has ended');
    const expected = hex(session.sign(utf8(`answer\n${answer.code}\n${count}\n`), answer.content));
    if (answer.headers.get('X-Signature') !== expected) {
      throw new Failure('error', 'The answer of the board has been changed on the way');
    }
    applyMask(session.mask, 1, count, answer.content);
    if (answer.code !== 200) throw new Failure('refused', sentence(decoder.decode(answer.content)));
    return answer;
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
