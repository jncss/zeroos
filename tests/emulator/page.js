// What the browser of the tests does in the administration page: the same as a person, as far as
// possible. `browser.rs` puts it in the page once it has loaded, and calls each step.
'use strict';
globalThis.steps = (() => {
  /** What nobody would see, such as something that the page is not allowed to load. */
  const problems = [];
  addEventListener('error', (event) => problems.push(event.message));
  addEventListener('unhandledrejection', (event) => problems.push(String(event.reason)));
  addEventListener('securitypolicyviolation', (event) => problems.push(`not allowed: ${event.blockedURI}`));

  /** Waits for something to be in the page. */
  const until = async (what, find, seconds = 20) => {
    const end = Date.now() + seconds * 1000;
    for (;;) {
      const found = find();
      if (found) return found;
      if (Date.now() > end) throw new Error(`the page does not show ${what}, but:\n${document.body.innerText.slice(0, 2000)}`);
      await sleep(30);
    }
  };
  const isVisible = (element) => element.getClientRects().length > 0;
  const all = (selector, root = document) => [...root.querySelectorAll(selector)].filter(isVisible);
  const buttonIn = (root, name) => all('button, nav a', root).find((element) =>
    !element.disabled && [element.textContent.trim(), element.getAttribute('aria-label')].includes(name));
  const press = async (name, where = () => document) =>
    (await until(`the button "${name}"`, () => where() && buttonIn(where(), name))).click();
  const inDialog = () => all('dialog').at(-1);
  const write = (input, text) => {
    input.value = text;
    input.dispatchEvent(new Event('input', { bubbles: true }));
  };
  /** Waits for one of the messages that are shown for a moment. */
  const told = async (text, seconds) => {
    const message = await until(`the message "${text}"`, () => all('.toast').find((toast) => toast.textContent.includes(text)), seconds);
    message.remove();
  };
  const open = async (name) => {
    await press(name);
    await until(`the section "${name}"`, () => document.querySelector('h1')?.textContent === name);
  };
  const row = (name) => all('tr').find((row) => all('.name, button.link', row).some((element) => element.textContent === name));
  const rowWith = (name, text) => until(`"${name}" with "${text}"`, () => row(name)?.textContent.includes(text));
  const drop = (selector, name, content) => {
    const dataTransfer = new DataTransfer();
    dataTransfer.items.add(new File([content], name));
    document.querySelector(selector).dispatchEvent(new DragEvent('drop', { dataTransfer, bubbles: true, cancelable: true }));
  };

  return {
    async signIn(user, password, expected) {
      const form = await until('the form', () => document.querySelector('.login form'));
      write(form.querySelector('[name=username]'), user);
      write(form.querySelector('[name=password]'), password);
      await press('Sign in');
      await until(`"${expected}"`, () => all('h1, .banner').some((element) => element.textContent.includes(expected)), 40);
    },

    async everySection() {
      const names = all('nav a').map((link) => link.textContent.trim());
      if (names.length < 10) throw new Error(`there are only these sections: ${names}`);
      for (const name of names) {
        await open(name);
        // What it has to ask the board for.
        await until(`something in "${name}"`, () => document.querySelector('main').innerText.length > 100);
        await sleep(500);
        const wrong = all('.toast.bad').map((toast) => toast.textContent);
        if (wrong.length) throw new Error(`${name}: ${wrong}`);
      }
    },

    async programs() {
      await open('Programs');
      await rowWith('web', 'running');
      await press('Stop', () => row('web'));
      await told('web has stopped');
      await rowWith('web', 'stopped');
      await press('Start', () => row('web'));
      await told('web has started');
      await rowWith('web', 'running');

      const copy = await readFile('/programs/hello.elf');
      drop('main .card', 'added.elf', copy);
      await told('added.elf is on the card');
      await rowWith('added', 'not started');
      await press('Start', () => row('added'));
      await rowWith('added', 'code 0');
      await press('Remove', () => row('added'));
      await press('Remove', inDialog);
      await told('added has been removed');
      await until('the list without "added"', () => !row('added'));
    },

    async files() {
      await open('Files');
      await press('programs', () => row('programs'));
      await until('the programs', () => row('hello.elf'));
      await press('microSD');
      await until('the root', () => row('programs'));
      // A name with a bit of everything, and a file that needs several pieces.
      const name = 'què és això (1).txt', content = new Uint8Array(1_200_000).map((_, i) => i * 7 >> 3);
      drop('main .card', name, content);
      await told(`${name} is on the card`, 60);
      await until('the new file', () => row(name));
      const back = await readFile(`/${name}`);
      if (back.length !== content.length || back.some((byte, i) => byte !== content[i])) throw new Error('the file comes back changed');
      await press('Rename', () => row(name));
      write(await until('the name', () => inDialog()?.querySelector('input')), 'notes.txt');
      await press('Rename', inDialog);
      await until('the new name', () => row('notes.txt') && !row(name));
      await press('Remove', () => row('notes.txt'));
      await press('Remove', inDialog);
      await told('notes.txt has been removed');
    },

    async settings() {
      await open('Settings');
      await until('the form', () => all('main input').length > 10);
      await press('Text');
      const area = await until('the text', () => document.querySelector('main textarea'));
      write(area, `${area.value}time.zone=Europe/Lisbon\n`);
      await press('Save');
      await press('Restart and try', inDialog);
      await until('that it is restarting', () => document.querySelector('.cover')?.textContent.includes('Trying out the new settings'));
      await told('The new settings work', 60);
    },

    async kernel(digits) {
      await open('Update');
      drop('.drop', 'kernel8.img', fromHex(digits));
      await press('Update', inDialog);
      await told('The new kernel works', 90);
      await until('that it is the usual one', () => document.querySelector('main')?.innerText.includes('usual'));
    },

    async signOut() {
      await press('Sign out');
      await until('the form', () => document.querySelector('.login form'));
      if (sessionStorage.length) throw new Error('the browser still knows who it was');
      if (problems.length) throw new Error(`there have been problems: ${problems.join('\n')}`);
    },
  };
})();
