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

    /** Programs that are kept in another folder until they are needed. */
    async origins() {
      await open('Files');
      await press('examples', () => row('examples'));
      await press('Move to programs', () => row('chat.elf'));
      await told('chat.elf is now in programs');
      await until('the examples without "chat"', () => !row('chat.elf') && row('client.elf'));
      await press('src', () => row('src'));
      await until('the sources', () => row('chat.rs') && row('web.rs'));
      await open('Programs');
      await press('Start', () => row('chat'));
      await rowWith('chat', 'running');
      await open('Files');
      await press('programs', () => row('programs'));
      await press('Move back to /examples', () => row('chat.elf'));
      await press('Stop and move', inDialog);
      await told('chat.elf is now in /examples');
      await until('the programs without "chat"', () => !row('chat.elf') && row('hello.elf'));

      await press('microSD');
      await press('New folder');
      write(await until('the name', () => inDialog()?.querySelector('input')), 'services');
      await press('Create', inDialog);
      await press('services', () => row('services'));
      await until('an empty folder', () => document.querySelector('main').innerText.includes('This folder is empty'));
      drop('main .card', 'mine.elf', await readFile('/programs/hello.elf'));
      await press('Move to programs', () => row('mine.elf'));
      await told('mine.elf is now in programs');
      // With another name, it still knows where it comes from.
      await open('Programs');
      await board.ask('save-cron', [], utf8('# start mine\n#0 8 * * *  start mine in the morning\n0 9 * * * stop hello\n'));
      await press('Start', () => row('mine'));
      await rowWith('mine', 'code 0');
      await press('Rename', () => row('mine'));
      write(await until('the name', () => inDialog()?.querySelector('input')), 'two words');
      await press('Rename', inDialog);
      await until('that it cannot be', () => inDialog()?.textContent.includes('a name can only have letters'));
      write(inDialog().querySelector('input'), 'hello');
      await press('Rename', inDialog);
      await until('that there is another one', () => inDialog()?.textContent.includes('already'));
      write(inDialog().querySelector('input'), 'ours');
      await press('Rename', inDialog);
      await told('mine is ours now');
      await until('the new name', () => row('ours') && !row('mine'));
      const jobs = decoder.decode(await readFile('/crontab.txt'));
      if (jobs !== '# start mine\n#0 8 * * *  start ours in the morning\n0 9 * * * stop hello\n') throw new Error(`the schedule is now ${jobs}`);
      await board.ask('save-cron', [], utf8(''));
      // And it is not the only one.
      await board.ask('add-program', ['time.elf'], await readFile('/examples/time.elf'));
      await open('Files');
      await open('Programs');
      await press('Move back to /services', () => row('ours'));
      await told('ours.elf is now in /services');
      await until('the list without "ours"', () => !row('ours') && row('time'));
      // It is still in the other place too.
      await press('Move back to /examples', () => row('time'));
      await press('Replace', inDialog);
      await told('time.elf is now in /examples');
      const names = (await board.json('files', '/services')).map(({ name }) => name);
      if (names.join() !== 'ours.elf') throw new Error(`in "services" there is ${names}`);
      const left = decoder.decode(await readFile('/system/origins.txt'));
      if (left) throw new Error(`these are still noted: ${left}`);
    },

    /** The programs cannot be changed as files, and only those that can run get in. */
    async closed() {
      const refused = async (why, action, parameters, content) => {
        const error = await board.ask(action, parameters, content).then(() => null, (error) => error);
        if (!error?.message.includes(why)) throw new Error(`${action} ${parameters}: ${error?.message ?? 'it has been done'}`);
      };
      const image = await readFile('/programs/hello.elf'), closed = 'only programs can be there', locked = 'protected';
      await refused(closed, 'write', ['/programs/x.elf'], image);
      await refused(closed, 'write', ['//Programs/hello.elf'], image);
      await refused(closed, 'append', ['/programs/x.elf', 0], image);
      await refused(closed, 'mkdir', ['/programs/folder']);
      await refused(closed, 'copy', ['/examples/time.elf', '/programs/time.elf', 0, '']);
      await refused(closed, 'rename', ['/examples/time.elf', '/programs/time.elf', '']);
      await refused(locked, 'rename', ['/programs/hello.elf', '/hello.elf', '']);
      await refused(locked, 'rename', ['/programs', '/others', '']);
      await refused(locked, 'remove', ['/programs/hello.elf']);
      // The folder that the programs share can be used, but it has to be there, and it is not in the backups.
      await refused(locked, 'remove', ['/tmp']);
      await board.ask('write', ['/tmp/note.txt'], utf8('x'));
      if ((await listCard()).some(({ path }) => path.startsWith('tmp'))) throw new Error('the backup has the folder "tmp"');
      await board.ask('remove', ['/tmp/note.txt']);
      // What people share is.
      await refused(locked, 'remove', ['/shared']);
      await board.ask('write', ['/shared/note.txt'], utf8('x'));
      const inBackup = (await listCard()).find(({ path }) => path === 'shared/note.txt');
      if (!inBackup || partOf(inBackup.path) !== 'shared') throw new Error('the backup does not have the shared files');
      await board.ask('remove', ['/shared/note.txt']);
      await refused(closed, 'move-from-programs', ['hello', '/programs', 'replace']);
      await refused(locked, 'move-from-programs', ['hello', '/system', '']);
      await refused('running', 'move-from-programs', ['web', '/examples', 'replace']);
      await refused('running', 'rename-program', ['web', 'other']);
      await refused('letters', 'add-program', ['../x.elf'], image);
      await refused('not', 'add-program', ['hello.elf'], utf8('something else'));
      // The same program, for a kernel that does not exist yet.
      const owner = [...image.keys()].find((i) => decoder.decode(image.subarray(i, i + 8)) === 'ZeroOS\0\0');
      const newer = image.slice();
      newer[owner + 8] = 200;
      await refused('newer', 'add-program', ['hello.elf'], newer);
      await writeFile('/newer.elf', newer);
      await refused('newer', 'move-to-programs', ['/newer.elf', 'newer', '']);
      await board.ask('remove', ['/newer.elf']);
      // One in Lua keeps its extension, and there are not two with the same name.
      await writeFile('/lamp.lua', utf8('print "lamp"'));
      await refused('already a program in hello.elf', 'move-to-programs', ['/lamp.lua', 'hello', 'replace']);
      await board.json('move-to-programs', '/lamp.lua', 'lamp', '');
      await refused('already a program in lamp.lua', 'add-program', ['lamp.elf'], image);
      await refused('already a program in hello.elf', 'rename-program', ['lamp', 'hello']);
      await board.json('rename-program', 'lamp', 'light');
      if (decoder.decode(await readFile('/programs/light.lua')) !== 'print "lamp"') throw new Error('"light.lua" is not as it was');
      await open('Programs');
      await press('Move back to /', () => row('light'));
      await told('light.lua is now in microSD');
      await board.ask('remove', ['/light.lua']);
      const same = await readFile('/programs/hello.elf');
      if (same.length !== image.length || same.some((byte, i) => byte !== image[i])) throw new Error('"hello" has changed');

      // One that does not fit in a single request.
      const large = new Uint8Array(1_200_000);
      large.set(image);
      await open('Programs');
      drop('main .card', 'large.elf', large);
      await told('large.elf is on the card', 60);
      await press('Start', () => row('large'));
      await rowWith('large', 'code 0');
      await press('Remove', () => row('large'));
      await press('Remove', inDialog);
      await told('large has been removed');
      const root = (await board.json('files', '/')).map(({ name }) => name);
      if (root.some((name) => name.startsWith('large'))) throw new Error(`something is left in ${root}`);

      // A backup where not everything can go back.
      const zip = zipWriter();
      zip.add('programs/', '', new Uint8Array(0));
      for (const [path, content] of [['programs/bad.elf', utf8('something else')], ['programs/back.elf', image], ['programs/notes.txt', utf8('notes')], ['data/back/state.txt', utf8('state')]]) zip.add(path, '', content);
      await open('Backup');
      drop('.drop', 'backup.zip', zip.end());
      await press('Restore', inDialog);
      await told('2 files restored', 60);
      await told('Not restored: Bad: it is not a valid ELF');
      const there = (await board.json('files', '/programs')).map(({ name }) => name).sort().join();
      if (there !== 'back.elf,hello.elf,web.elf') throw new Error(`the programs are ${there}`);
      await board.json('rename-program', 'back', 'again');
      if (decoder.decode(await readFile('/data/again/state.txt')) !== 'state') throw new Error('what it had saved has changed');
      await board.json('remove-program', 'again');

      // It is not known where this one comes from, so that it has to be told.
      await board.ask('add-program', ['plain.elf'], image);
      await open('Files');
      await press('programs', () => row('programs'));
      await until('the programs', () => row('plain.elf'));
      if (!buttonIn(row('hello.elf'), 'Move back to /examples')) throw new Error('"hello" cannot go back to the examples');
      for (const name of ['Upload', 'New folder']) if (buttonIn(document, name)) throw new Error(`there is "${name}" in the programs`);
      for (const name of ['Rename', 'Move', 'Remove']) if (buttonIn(row('plain.elf'), name)) throw new Error(`a program can be changed with "${name}"`);
      drop('main .card', 'dropped.elf', image);
      await told('Programs are added in');
      await press('Move to another folder', () => row('plain.elf'));
      await until('the folders', () => buttonIn(inDialog() ?? document.createElement('p'), 'services'));
      if (buttonIn(inDialog(), 'programs')) throw new Error('the programs can be chosen');
      await press('services', inDialog);
      await until('the folder', () => buttonIn(inDialog(), 'Up one level'));
      await press('Move here', inDialog);
      await told('plain.elf is now in /services');
      await until('the programs without "plain"', () => !row('plain.elf') && row('web.elf'));
      await press('microSD');
      await press('services', () => row('services'));
      await press('Move to programs', () => row('plain.elf'));
      await told('plain.elf is now in programs');
    },

    /** Programs in Lua, alone and with their own folder. What runs them here is "hello". */
    async scripts() {
      const textOf = async (path) => decoder.decode(await readFile(path));
      const expect = async (path, text) => { if (await textOf(path) !== text) throw new Error(`${path} has: ${await textOf(path)}`); };
      const refused = async (why, action, parameters, content) => {
        const error = await board.ask(action, parameters, content).then(() => null, (error) => error);
        if (!error?.message.includes(why)) throw new Error(`${action} ${parameters}: ${error?.message ?? 'it has been done'}`);
      };
      const area = () => until('the editor', () => inDialog()?.querySelector('textarea'));
      await board.ask('add-program', ['lua.elf'], await readFile('/programs/hello.elf'));
      await open('Programs');
      drop('main .card', 'notes.txt', 'x');
      await told('programs end in .elf or .lua');
      drop('main .card', 'lamp.lua', 'print "lamp"\r\n-- on\r\n');
      await told('lamp.lua is on the card');
      await until('the program', () => row('lamp'));
      if (buttonIn(row('hello'), 'Edit')) throw new Error('"hello" can be edited');
      await press('Edit', () => row('lamp'));
      const text = await area();
      if (!inDialog().querySelector('.is-comment')) throw new Error('Lua has no colours');
      write(text, text.value.replace('on', 'off'));
      await press('Save', inDialog);
      await told('lamp.lua saved');
      await expect('/programs/lamp.lua', 'print "lamp"\r\n-- off\r\n');
      await rowWith('lamp', 'not started');
      await press('Edit', () => row('lamp'));
      write(await area(), 'print "\0"');
      await press('Save and start', inDialog);
      await until('that it cannot be', () => inDialog()?.textContent.includes('it is not a text in Lua'));
      write(await area(), 'print "new"');
      await press('Save and start', inDialog);
      await told('lamp.lua saved, and lamp has started');
      await rowWith('lamp', 'code 0');
      await expect('/programs/lamp.lua', 'print "new"');

      // A folder, as the browser gives it.
      const folder = (files) => Object.entries(files).map(([path, content]) =>
        Object.defineProperty(new File([content], path.split('/').pop()), 'webkitRelativePath', { value: path }));
      await uploadProject(folder({ 'garden/valve.lua': '' }));
      await told('main.lua is missing');
      await uploadProject(folder({ 'garden/main.lua': 'require "parts.valve"', 'garden/parts/valve.lua': 'return 1', 'garden/old.lua': '', 'garden/.git/HEAD': 'x' }));
      await told('garden is on the card, with 3 files');
      await uploadProject(folder({ 'garden/main.lua': 'require "parts.valve"', 'garden/parts/valve.lua': 'return 2', 'garden/page.html': '<p>' }));
      await told('garden is on the card, with 3 files');
      const names = async (path) => (await board.json('files', path)).map(({ name }) => name).sort().join();
      if (await names('/programs/garden') !== 'main.lua,page.html,parts') throw new Error(`the project has ${await names('/programs/garden')}`);
      if (await names('/tmp')) throw new Error(`something is left: ${await names('/tmp')}`);

      // Its files are changed like the others, but what runs has to stay.
      await press('Edit', () => row('garden'));
      await until('its files', () => row('page.html') && row('main.lua'));
      for (const name of ['Rename', 'Move', 'Remove']) if (buttonIn(row('main.lua'), name)) throw new Error(`main.lua can be changed with "${name}"`);
      await press('main.lua', () => row('main.lua'));
      write(await area(), 'require "parts.valve" -- changed');
      await press('Save and start', inDialog);
      await told('garden/main.lua saved, and garden has started');
      await expect('/programs/garden/main.lua', 'require "parts.valve" -- changed');
      await press('New file');
      write(await until('the name', () => inDialog()?.querySelector('input')), 'pump.lua');
      await press('Write it', inDialog);
      write(await area(), 'return {}');
      await press('Save', inDialog);
      await told('pump.lua saved');
      await until('the new file', () => row('pump.lua'));
      await press('Remove', () => row('page.html'));
      await press('Remove', inDialog);
      await told('page.html has been removed');
      await refused('protected', 'remove', ['/programs/garden/main.lua']);
      await refused('protected', 'rename', ['//Programs/garden/MAIN.lua', '/x.lua', '']);
      await refused('protected', 'remove', ['/programs/garden']);
      await refused('only programs can be there', 'write', ['/programs/other/x.lua'], utf8('x'));
      await refused('only programs can be there', 'mkdir', ['/programs/other']);

      // It is renamed, saved and moved whole.
      await open('Programs');
      await press('Rename', () => row('garden'));
      write(await until('the name', () => inDialog()?.querySelector('input')), 'lamp');
      await press('Rename', inDialog);
      await until('that there is another one', () => inDialog()?.textContent.includes('already a program in lamp.lua'));
      write(inDialog().querySelector('input'), 'orchard');
      await press('Rename', inDialog);
      await told('garden is orchard now');
      const found = await listCard(), paths = found.map(({ path }) => path);
      for (const path of ['programs/lamp.lua', 'programs/orchard/', 'programs/orchard/main.lua', 'programs/orchard/parts/valve.lua']) {
        if (!paths.includes(path)) throw new Error(`the backup does not have ${path}`);
      }
      const zip = zipWriter();
      for (const { path } of found.filter(({ path }) => /^programs\/(orchard|lamp)/.test(path))) zip.add(path, '', path.endsWith('/') ? new Uint8Array(0) : await readFile(`/${path}`));
      zip.add('programs/stray/x.lua', '', utf8('x'));
      await board.ask('write', ['/programs/orchard/later.lua'], utf8('x'));
      await board.json('remove-program', 'lamp');
      await open('Backup');
      drop('.drop', 'backup.zip', zip.end());
      await press('Restore', inDialog);
      await told('4 files restored', 60);
      if (await names('/programs/orchard') !== 'main.lua,parts,pump.lua') throw new Error(`the restored project has ${await names('/programs/orchard')}`);
      await expect('/programs/orchard/parts/valve.lua', 'return 2');

      await open('Programs');
      await press('Move to another folder', () => row('orchard'));
      await press('services', inDialog);
      await until('the folder', () => buttonIn(inDialog(), 'Up one level'));
      await press('Move here', inDialog);
      await told('orchard is now in /services');
      await open('Files');
      await press('services', () => row('services'));
      await press('Move to programs', () => row('orchard'));
      await told('orchard is now in programs');
      await open('Programs');
      await press('Move back to /services', () => row('orchard'));
      await told('orchard is now in /services');
      await board.ask('remove', ['/services/orchard']);
      await press('Remove', () => row('lamp'));
      await press('Remove', inDialog);
      await told('lamp has been removed');
      await board.json('remove-program', 'lua');
    },

    /** One made by goisam, with two tables: some clients, and readings that refer to them. */
    async database() {
      const cells = (name) => all('tbody tr').filter((row) => row.cells[0].innerText === name);
      const field = (name) => until(`the field "${name}"`, () => inDialog()?.querySelector(`[aria-label="${name}"]`));
      const ask = (action, request) => askDatabase('/shop.db', action, request);
      await open('Files');
      await press('shop.db', () => row('shop.db'));
      await until('the tables', () => document.querySelector('h1').textContent === 'Database' && all('.logs aside button').length === 3);
      if (document.querySelector('nav [aria-current]').textContent !== 'Files') throw new Error('the menu does not show where it is');
      await until('the clients', () => cells('1').length && document.querySelector('.pager').innerText.includes('records'));
      const before = all('tbody tr').length;

      // A new one, which is then changed, copied and removed.
      await press('Add');
      write(await field('name'), 'Núria "Ñ"\nsecond line');
      if (!(await field('id')).disabled || !(await field('city')).disabled) throw new Error('the number or the empty city can be written');
      await press('Add', inDialog);
      await told('Record added');
      await until('the new record', () => all('tbody tr').length === before + 1);
      const added = (await ask('db-rows', { table: 'clients', reverse: true, count: 1 })).rows[0];
      if (added.cells[1] !== 'Núria "Ñ"\nsecond line' || added.cells[2] !== null) throw new Error(`the new record has ${added.cells}`);
      const id = added.cells[0];
      await press(id, () => cells(id)[0]);
      const box = await until('the box', () => inDialog()?.querySelector('.record [type=checkbox]'));
      box.click();
      write(await field('city'), 'Olot');
      // Meanwhile, somebody else changes it.
      await ask('db-save', { table: 'clients', key: added.key, values: { notes: 'from another place' } });
      await press('Save', inDialog);
      await until('that it has changed', () => inDialog()?.textContent.includes('has changed since you opened it'));
      await press('Cancel', inDialog);
      await press(id, () => cells(id)[0]);
      (await until('the box', () => inDialog()?.querySelector('.record [type=checkbox]'))).click();
      write(await field('city'), 'Olot');
      await press('Save', inDialog);
      await told('Record saved');
      const { values } = await ask('db-record', { table: 'clients', key: added.key });
      if (values.map((value) => value.text).slice(2).join() !== 'Olot,from another place') throw new Error('the record has not been saved well');
      await press(id, () => cells(id)[0]);
      await press('Copy', inDialog);
      await until('the copy', () => inDialog()?.textContent.includes('New record'));
      await press('Add', inDialog);
      await told('Record added');
      await until('the copy', () => all('tbody tr').length === before + 2);
      for (const which of [Number(id) + 1, id]) {
        await press(String(which), () => cells(String(which))[0]);
        await press('Remove', () => inDialog()?.querySelector('.row'));
        await until('the question', () => inDialog()?.textContent.includes('cannot be undone'));
        await press('Remove', inDialog);
        await told('Record removed');
        await until('one less', () => !cells(String(which)).length);
      }

      // From a client to its readings, and back.
      await press('1', () => cells('1')[0]);
      await until('its readings', () => inDialog()?.querySelector('.links button'));
      inDialog().querySelector('.links button').click();
      await until('the filter', () => all('.chip')[0]?.textContent === 'client is 1');
      const dates = await until('the readings', () => all('tbody tr').length > 5 && all('tbody tr td:nth-child(2)').map((cell) => cell.innerText));
      if (!dates.every((date) => /^2027-01-1[45] \d\d:\d\d:\d\d/.test(date))) throw new Error(`the dates are ${dates.slice(0, 3)}`);
      all('tbody tr')[0].click();
      await field('value');
      write(await field('value'), 'x');
      await press('Save', inDialog);
      await until('that it is wrong', () => inDialog()?.textContent.includes('it must be a number'));
      write(await field('value'), '-0,1');
      await press('Save', inDialog);
      await told('Record saved');
      await until('the new value', () => all('tbody tr')[0].cells[2].innerText === '-0.1');
      all('tbody tr')[0].click();
      await until('its client', () => inDialog()?.querySelector('.links button'));
      inDialog().querySelector('.links button').click();
      await until('only that client', () => all('.chip')[0]?.textContent === 'id is 1' && all('tbody tr').length === 1);
      // It cannot be left without its readings.
      await press('1', () => cells('1')[0]);
      await press('Remove', () => inDialog()?.querySelector('.row'));
      await until('the question', () => inDialog()?.textContent.includes('cannot be undone'));
      await press('Remove', inDialog);
      await told('There are records that refer to it in readings.client');

      await press('Remove the filter');
      await until('all of them', () => all('tbody tr').length === before);
      await press('Filter');
      (await until('the fields', () => inDialog()?.querySelector('select'))).value = '1';
      inDialog().querySelector('select').dispatchEvent(new Event('change'));
      write(inDialog().querySelector('textarea'), 'ÀNGE');
      await press('Show', inDialog);
      await until('only those', () => all('.chip')[0]?.textContent === 'name contains ÀNGE' && all('tbody tr').length === 1);

      // Pages: with these there are 60 readings, and 50 of them in the first one.
      for (let i = 0; i < 19; i++) {
        await ask('db-save', { table: 'readings', new: true, values: { sensor: 'attic', at: String(i), client: String(1 + i % 2) } });
      }
      const inList = (name) => all('.logs aside button').find((element) => element.firstChild.textContent === name);
      const pageIs = (text, count) => until(`"${text}"`, () => document.querySelector('.pager')?.innerText.includes(text) && all('tbody tr').length === count);
      const shownRows = () => all('tbody tr').map((row) => row.innerText);
      inList('readings').click();
      await pageIs('1–50 of 60 records', 50);
      const firstPage = shownRows();
      if (!buttonIn(document, 'Last page') || buttonIn(document, 'Previous page')) throw new Error('the first page does not have the right buttons');
      await press('Next page');
      await pageIs('51–60 of 60 records', 10);
      const lastPage = shownRows();
      if (new Set([...firstPage, ...lastPage]).size !== 60 || buttonIn(document, 'Next page')) throw new Error('the pages do not have all the records');
      await press('Previous page');
      await pageIs('1–50 of 60 records', 50);
      if (shownRows().join() !== firstPage.join()) throw new Error('the first page is not the same when going back');
      await press('Last page');
      await pageIs('51–60 of 60 records', 10);
      if (shownRows().join() !== lastPage.join()) throw new Error('the last page is not the same');
      const sizes = document.querySelector('.pager select');
      sizes.value = '25';
      sizes.dispatchEvent(new Event('change'));
      await pageIs('1–25 of 60 records', 25);
      await press('Last page');
      await pageIs('51–60 of 60 records', 10);
      await press('Previous page');
      await pageIs('26–50 of 60 records', 25);
      if (shownRows().join() !== firstPage.slice(25).join()) throw new Error('the page in the middle is not right');
      await press('Read again');
      await pageIs('26–50 of 60 records', 25);
      await press('client');
      await pageIs('1–25 of 60 records', 25);
      const clients = () => all('tbody tr').map((row) => row.cells[5].innerText).join('');
      if (!/^1+2*$/.test(clients())) throw new Error('it is not sorted by the client');
      await press('client');
      await until('the other order', () => /^2+1*$/.test(clients()));
      inList('clients').click();
      await until('the clients', () => cells('1').length);
      // What is not a database, or cannot be touched, is not opened as one.
      for (const [path, why] of [['/programs/hello.elf', 'protected'], ['/examples/hello.elf', 'not a database'], ['/none.db', 'not found'], ['/examples', 'not a file']]) {
        const error = await askDatabase(path, 'db-tables').then(() => null, (error) => error);
        if (!error?.message.includes(why)) throw new Error(`${path}: ${error?.message ?? 'it opens'}`);
      }
      if ((await board.json('files', '/')).some(({ name }) => name === 'none.db')) throw new Error('a database has been made');
    },

    /** Goes on from `database`: changes what the tables are like. */
    async structure() {
      const text = () => document.querySelector('main').innerText;
      const shows = (what) => until(`"${what}"`, () => !inDialog() && text().includes(what));
      const labelled = (name) => until(`"${name}"`, () => inDialog()?.querySelector(`[aria-label="${name}"]`));
      const field = (name) => until(`the field "${name}"`, () => all('label', inDialog() ?? document.head).find((label) => label.firstChild.textContent.startsWith(name))?.querySelector('input, select, textarea'));
      const choose = (select, name) => {
        select.value = [...select.options].find((option) => option.text === name).value;
        select.dispatchEvent(new Event('change', { bubbles: true }));
      };
      const rename = async (old, name, where = () => row(old)) => {
        await press('Rename', where);
        write(await field('New name'), name);
        await press('Rename', inDialog);
        await until(`"${name}"`, () => !inDialog() && text().includes(name));
      };
      const remove = async (name, done) => {
        await press('Remove', () => row(name));
        await press('Remove', inDialog);
        await told(done);
      };
      const refused = async (what) => {
        await until(`"${what}"`, () => inDialog()?.textContent.includes(what));
        await press('Cancel', inDialog);
      };
      await press('Structure');
      await shows('numbered by itself');

      await press('New table');
      write(await field('Name'), 'towns');
      choose(await labelled('Type'), 'text');
      write(await labelled('Name of the field'), 'code');
      await press('Create', inDialog);
      await told('Table created');
      await until('the new table', () => text().includes('It has no index') && row('code')?.innerText.includes('key'));
      await press('New table');
      write(await field('Name'), 'towns');
      await press('Create', inDialog);
      await refused('There is already a table "towns"');

      await press('Add field');
      write(await field('Name'), 'people');
      choose(await field('Type'), 'positive number');
      write(await field('Value for'), '-1');
      await press('Add', inDialog);
      await until('that it is wrong', () => inDialog()?.textContent.includes('it must be from 0'));
      write(await field('Value for'), '7');
      await press('Add', inDialog);
      await told('Field added');
      await rename('people', 'inhabitants');
      await press('Records');
      await until('no records', () => text().includes('The table has no records'));
      await press('Add');
      write(await labelled('code'), 'Vic');
      write(await labelled('inhabitants'), '47000');
      await press('Add', inDialog);
      await told('Record added');

      // The clients that there are have this city, or none.
      all('.logs aside button').find((element) => element.firstChild.textContent === 'clients').click();
      await until('the clients', () => all('tbody tr').length > 1);
      await press('Structure');
      await press('Refer to another table', () => row('name'));
      choose(await field('Table'), 'towns');
      await press('Save', inDialog);
      await refused('Some values of "name" are not in "towns"');
      await press('Refer to another table', () => row('city'));
      choose(await field('Table'), 'towns');
      await press('Save', inDialog);
      await told('Field changed');
      await shows('refers to towns');
      const tools = () => document.querySelector('.tools');
      await rename('clients', 'customers', tools);

      await press('Add index');
      choose(await labelled('Field'), 'name');
      (await field('largest first')).click();
      (await field('ignoring case and accents')).click();
      await press('Another field', inDialog);
      choose(inDialog().querySelectorAll('[aria-label="Field"]')[1], 'id');
      if (all('label', inDialog()).filter((label) => label.textContent.startsWith('ignoring')).length !== 1) throw new Error('numbers can ignore case');
      if ((await field('Name')).value !== 'name_id') throw new Error(`the name is ${(await field('Name')).value}`);
      (await field('Without repeated values')).click();
      await press('Add', inDialog);
      await told('Index added');
      await until('the index', () => row('name_id'));
      await rename('name_id', 'both');
      if (!row('both').innerText.includes('name, largest first, ignoring case and accents + id')) throw new Error(`the index is ${row('both').innerText}`);
      await remove('both', 'both has been removed');
      await press('Remove', () => all('.part')[1] && [...all('tr', all('.part')[1])].find((row) => row.cells[0].innerText === 'city'));
      await press('Remove', inDialog);
      await told('it needs an index');

      // What others refer to stays, until they no longer do.
      const table = async (name) => {
        all('.logs aside button').find((element) => element.firstChild.textContent === name).click();
        await until(`the table "${name}"`, () => document.querySelector('.logs aside [aria-current]')?.firstChild.textContent === name);
      };
      await table('towns');
      await press('Empty', tools);
      await press('Empty', inDialog);
      await told('There are records that refer to it in customers.city');
      await table('customers');
      await press('Remove', () => row('city'));
      await until('that the index goes too', () => inDialog()?.textContent.includes('the index city is removed too'));
      await press('Remove', inDialog);
      await told('city has been removed');
      await until('no city', () => !row('city'));
      await table('towns');
      await press('Empty', tools);
      await press('Empty', inDialog);
      await told('towns is empty');

      // Whole numbers can be seen as dates.
      await press('Add field');
      write(await field('Name'), 'since');
      choose(await field('Type'), 'whole number');
      await press('Add', inDialog);
      await told('Field added');
      await press('Show as dates', () => row('since'));
      await told('Field changed');
      await until('the dates', () => row('since').cells[1].innerText === 'date');

      for (const name of ['readings', 'customers', 'towns']) {
        await table(name);
        await press('Remove', tools);
        await until('how many it has', () => /It has \d+ records/.test(inDialog()?.textContent));
        await press('Remove', inDialog);
        await told(`${name} has been removed`);
      }
      await shows('The database has no tables');
      await press('New table');
      write(await field('Name'), 'last');
      await press('Create', inDialog);
      await told('Table created');
      await until('its key', () => row('id')?.innerText.includes('numbered by itself'));
    },

    async newDatabase() {
      const name = () => until('the name', () => inDialog()?.querySelector('input'));
      await open('Files');
      await press('shared', () => row('shared'));
      await until('the folder', () => location.hash === '#files/shared' && buttonIn(document, 'Up one level'));
      await press('New database');
      write(await name(), 'my stock');
      await press('Create', inDialog);
      await until('the database', () => location.hash === '#database/shared/my%20stock.db' && document.querySelector('main').innerText.includes('The database has no tables'));
      await press('New table');
      write(await name(), 'parts');
      await press('Create', inDialog);
      await told('Table created');
      await until('its key', () => row('id')?.innerText.includes('numbered by itself'));

      // What is already there stays as it is, and a database cannot be anywhere.
      await press('shared');
      await press('New database', () => row('my stock.db') && document);
      write(await name(), 'MY STOCK.db');
      await press('Create', inDialog);
      await until('that it is there', () => inDialog()?.textContent.includes('already something with that name'));
      await press('Cancel', inDialog);
      const kept = await askDatabase('/shared/my stock.db', 'db-tables');
      if (kept.length !== 1 || kept[0].name !== 'parts') throw new Error(`it has ${JSON.stringify(kept)}`);
      await writeFile('/shared/empty.db', new Uint8Array(0));
      for (const [path, why] of [['/shared/empty.db', 'already something'], ['/shared', ''], ['/programs/new.db', 'only programs'], ['/system/new.db', 'protected'], ['/settings.txt', 'protected'], ['/nowhere/new.db', 'not found'], ['', '']]) {
        const error = await board.json('db-create', path).then(() => null, (error) => error);
        if (error?.kind !== 'refused' || !error.message.includes(why)) throw new Error(`${path}: ${error?.message ?? 'it is made'}`);
      }
      if ((await board.json('files', '/shared')).find(({ name }) => name === 'empty.db').size) throw new Error('an empty file has been changed');
      for (const file of ['my stock.db', 'empty.db']) await board.json('remove', `/shared/${file}`);
    },

    /** Somebody is in the chat, and two are at the web without asking for anything: it gets tired of them. */
    async connections() {
      await open('Network');
      await press('Connections', () => document.querySelector('.tabs'));
      const rows = (place) => [...all('main section')[place]?.querySelectorAll('tbody tr') ?? []].map((row) => [...row.cells].map((cell) => cell.innerText.trim()));
      const tired = 'web\ncomes in by port 8080,closing\nThe program has finished, but the other end has not';
      const expected = ['chat\ncomes in by port 8082,open', tired, tired];
      const found = () => rows(0).filter(([program]) => !program.startsWith('ZeroOS')).map(([program, , state]) => [program, state].join()).sort();
      await until('the connections of the programs', () => found().join('|') === expected.join('|'));
      await until('the name of the router', () => rows(0)[0][1] === '192.168.77.1\nrouter.home · gateway');
      if (!rows(0).some(([program]) => program === 'ZeroOS\ncomes in by port 88')) throw new Error('this page is not there');
      const ports = rows(1).map((cells) => cells.slice(0, 2).join()).join('|');
      if (ports !== '88,ZeroOS|8080,web|8082,chat') throw new Error(`the ports are ${ports}`);
      const { connections } = await board.json('net-connections');
      const chat = connections.find(({ program }) => program === 'chat');
      if (chat.port !== 8082 || !chat.incoming || chat.seconds > 60 || chat.unread) throw new Error(JSON.stringify(chat));
    },

    async noConnections() {
      await until('that they have left', () => !all('main section')[0].innerText.match(/chat|web/) && all('main section')[0].innerText.includes('finished in the last minute'));
    },

    async network() {
      const tab = async (name) => {
        await press(name, () => document.querySelector('.tabs'));
        await until(`the tool "${name}"`, () => document.querySelector('.tabs [aria-selected="true"]')?.textContent === name);
      };
      const shown = (...texts) => until(`"${texts.join('", "')}"`, () => texts.every((text) => document.querySelector('main').innerText.includes(text)));
      const fill = async (label, text) => {
        const input = await until(`the field "${label}"`, () => all('main label').find((field) => field.textContent.startsWith(label))?.querySelector('input, select'));
        write(input, text);
      };
      const rows = () => all('main tbody tr').map((row) => [...row.cells].map((cell) => cell.innerText.trim()));
      await open('Network');
      const check = async (...texts) => {
        await press('Check', () => document.querySelector('main form'));
        await until('that it has finished', () => document.querySelector('main .banner.good, main .banner.warn, main .stack .banner.bad') && buttonIn(document.querySelector('main form'), 'Check'), 40);
        await shown(...texts);
      };
      const states = () => rows().map((cells) => cells[2]).join();
      await check('Everything works', 'cable, 0 dBm', '192.168.77.50/24', '192.168.77.1,', '1.1.1.1 answers in', '192.168.77.1 finds example.com');
      if (states() !== 'fine,fine,fine,fine,fine,fine') throw new Error(`it is ${states()}`);
      // What cannot happen here is made up.
      const { json } = board;
      const pretend = async (changes, ...expected) => {
        board.json = (action, ...parameters) => {
          const answer = changes[action]?.(...parameters);
          return answer === undefined ? json.call(board, action, ...parameters) : typeof answer === 'string' ? Promise.reject(new Failure('refused', answer)) : Promise.resolve(answer);
        };
        try { await check(...expected); } finally { board.json = json; }
      };
      const now = await board.json('status'), silence = { outcome: 'silence' };
      const isOutside = (address) => !address.startsWith('192.168.');
      await pretend({ status: () => ({ ...now, wifi: { ...now.wifi, signal: -82 } }) }, 'The Wi-Fi signal is weak');
      await pretend({ status: () => ({ ...now, network: { ...now.network, gateway: '' }, time: null }), 'net-ping': () => 'no way', 'net-connect': () => 'no way', 'net-lookup': () => 'no answer' }, 'does not know which the router is', 'Not known');
      if (states() !== 'fine,fine,wrong,wrong,wrong,wrong') throw new Error(`it is ${states()}`);
      await pretend({ 'net-ping': (address) => isOutside(address) ? undefined : silence, 'net-neighbors': () => [] }, 'The router does not answer');
      await pretend({ 'net-ping': () => silence, 'net-connect': (address) => address === '8.8.8.8' ? { outcome: 'open', time: 12 } : silence }, 'Everything works', 'is there, but does not answer to pings', '8.8.8.8 answers in 12 ms, but not to pings');
      await pretend({ 'net-ping': (address) => isOutside(address) ? silence : undefined, 'net-connect': () => silence }, 'Neither 1.1.1.1 nor 8.8.8.8 answers', 'not letting the board reach the internet');
      await pretend({ 'net-lookup': (name, kind, server) => server ? { records: [{}] } : 'the name server does not answer' }, 'but 1.1.1.1 does', '192.168.77.1: the name server does not answer');
      let turn = 0;
      await pretend({ 'net-ping': (address) => isOutside(address) || ++turn % 4 ? undefined : silence }, '2 of 10 pings lost', 'The connection with the router is bad');
      for (const [address, port, expected] of [['192.168.77.50', 88, 'open'], ['192.168.77.1', 9, 'closed'], ['9.9.9.9', 443, 'silence']]) {
        const { outcome } = await board.json('net-connect', address, port);
        if (outcome !== expected) throw new Error(`${address}, port ${port}: ${outcome}`);
      }

      await tab('Ping');
      await fill('Name or address', 'https://somewhere.test/page');
      await press('Ping', () => document.querySelector('main form'));
      await shown('somewhere.test (192.168.77.1)', 'Answer from 192.168.77.1');
      await until('the four of them', () => rows().length === 4 && buttonIn(document.querySelector('main form'), 'Ping'));
      const times = rows().map((cells) => cells[2]);
      if (!times.every((time) => /^(< 1|\d+) ms$/.test(time)) || !document.querySelector('main').innerText.includes('0%')) throw new Error(`the times are ${times}`);
      // Another device of the network, by the name that it says.
      await fill('Name or address', 'router.local');
      await fill('How many', '');
      await press('Ping', () => document.querySelector('main form'));
      await shown('router.local (192.168.77.1)');
      await until('two of them', () => rows().length === 2);
      await press('Stop', () => document.querySelector('main form'));
      await until('that it stops', () => buttonIn(document.querySelector('main form'), 'Ping'));
      for (const [name, why] of [['missing.test', 'does not exist'], ['nobody.local', 'no device says'], ['1.2.3', 'neither a name'], ['', 'neither a name']]) {
        const error = await board.json('net-resolve', name).then(() => null, (error) => error);
        if (!error?.message.toLowerCase().includes(why)) throw new Error(`${name}: ${error?.message ?? 'it is found'}`);
      }
      const ping = (...parameters) => board.json('net-ping', ...parameters).catch((error) => ({ outcome: error.message }));
      for (const [parameters, expected] of [[['192.168.77.50', 64, 56], 'reply'], [['127.0.0.1', 64, 0], 'reply'], [['9.9.9.9', 64, 1472], 'reply'], [['9.9.9.9', 64, 1473], 'The size can'],
        [['192.168.77.99', 64, 56], 'silence'], [['224.0.0.1', 64, 56], 'There is no network'], [['9.9.9.9', 0, 56], 'The size'], [['x', 64, 56], 'The request is not valid']]) {
        const { outcome } = await ping(...parameters);
        if (!outcome.startsWith(expected)) throw new Error(`ping ${parameters}: ${outcome}`);
      }

      await tab('Traceroute');
      await fill('Name or address', '9.9.9.9');
      await press('Trace', () => document.querySelector('main form'));
      await shown('router.home 192.168.77.1', 'router.home 10.0.0.1', 'router.home 9.9.9.9', 'it arrives after 2 routers');
      if (rows().length !== 3) throw new Error(`the way is ${rows().join('\n')}`);
      await fill('Name or address', '203.0.113.1');
      await press('Trace', () => document.querySelector('main form'));
      await shown('the device does not answer to its router');

      await tab('Name lookup');
      await fill('Name or address', 'somewhere.test');
      await press('Look up', () => document.querySelector('main form'));
      await shown('from 192.168.77.1', '10 mail.somewhere.test', 'hello world');
      if (rows().length !== 3) throw new Error(`the records are ${rows().join('\n')}`);
      await fill('Name or address', '9.9.9.9');
      await press('Look up', () => document.querySelector('main form'));
      await until('the name', () => rows().join() === 'PTR,router.home,9.9.9.9.in-addr.arpa,1 min');
      await fill('Name or address', 'missing.test');
      await press('Look up', () => document.querySelector('main form'));
      await told('The name does not exist');

      await tab('Port');
      const knock = async (host, port, ...texts) => {
        const before = rows().length;
        await fill('Name or address', host);
        // As when going to the next field.
        document.querySelector('main label input').dispatchEvent(new Event('change'));
        if (port) await fill('Port', port);
        await press('Check', () => document.querySelector('main form'));
        const [row] = await until(`the answer of ${host}`, () => rows().length > before && rows());
        if (!texts.every((text) => row.join('\n').includes(text))) throw new Error(`${host}: ${row.join()}`);
        await until('that it has finished', () => buttonIn(document.querySelector('main form'), 'Check'));
      };
      // The port can come with the name.
      await knock('http://zeroos-emulator.local:88/', '', 'zeroos-emulator.local\n127.0.0.1', '88', 'open', 'ms');
      await knock('192.168.77.1', '22', '22\nSSH', 'closed', 'nothing attends');
      await knock('9.9.9.9', '443', 'no answer', '—');
      await fill('Name or address', 'missing.test');
      await press('Check', () => document.querySelector('main form'));
      await told('The name does not exist');
      if (rows().length !== 3) throw new Error(`the results are ${rows().join('\n')}`);
      location.hash = '#network/port/192.168.77.50:88';
      await until('the port of the address', () => rows().length === 1 && rows()[0].join().includes('open'));

      await tab('Devices');
      await shown('Press “Scan”');
      await press('Scan');
      await shown('2 devices', '192.168.77.1 – 192.168.77.254', 'ago', 'router.home', 'this board', 'gateway', '02:00:00:00:00:01');
      await press('Ping', () => all('main tr').find((row) => row.textContent.includes('gateway')));
      await shown('Answer from 192.168.77.1');
      if (location.hash !== '#network/ping/192.168.77.1') throw new Error(`it is in ${location.hash}`);

      await tab('Services');
      await shown('Press “Search”');
      await press('Search');
      await shown('2 services', 'ago', 'web page', '192.168.77.30:8000', 'web.local', 'Office, 2nd. floor', '_ink._tcp · Inkwell 3000', '192.168.77.31:631', 'printer.local');
      const links = all('main table a').map((link) => link.href).join();
      if (links !== 'http://192.168.77.30:8000/start%20page') throw new Error(`the links are ${links}`);

      await tab('Speed');
      await press('Measure', () => document.querySelector('main form'));
      await until('that it has finished', () => all('main .figures').length === 2 && buttonIn(document.querySelector('main form'), 'Measure'), 60);
      const speeds = all('main .figures').map((figures) => figures.innerText.replace(/\s+/g, ' '));
      if (!speeds.every((text) => /^Speed \d+\.\d Mbit\/s In a second [\d.]+ [KM]iB Sent [\d.]+ MiB/.test(text))) throw new Error(`the speeds are ${speeds.join('; ')}`);
      await tab('ARP table');
      await shown('192.168.77.1', '02:00:00:00:00:01', 'valid');
    },

    async wake() {
      // On a narrow screen, the state is under the name.
      const rows = () => all('main tbody tr').map((row) => [...row.cells].slice(0, 2).filter(isVisible).map((cell) => cell.innerText).join(' ').trim().replace(/\s+/g, ' '));
      const rowOf = (name) => () => all('main tbody tr').find((row) => row.textContent.includes(name));
      const fill = (values) => {
        for (const [label, value] of Object.entries(values)) write(all('label', inDialog()).find((field) => field.textContent.startsWith(label)).querySelector('input'), value);
      };
      const file = async () => new TextDecoder().decode(await board.ask('read', ['/computers.txt', 0]));
      await press('Wake', () => document.querySelector('.tabs'));
      await until('that there are none', () => document.querySelector('main').innerText.includes('There are no computers yet'));
      // One that is on, chosen from the list.
      await press('Add');
      const devices = await until('the devices', () => inDialog()?.querySelector('select'));
      devices.value = '02:00:00:00:00:01';
      devices.dispatchEvent(new Event('change', { bubbles: true }));
      fill({ Name: 'The router' });
      await press('Add', inDialog);
      await told('Computer added');
      await until('that it is on', () => rows().join() === 'The router 192.168.77.1 02:00:00:00:00:01 on');
      await press('Wake', rowOf('The router'));
      await told('Signal sent to The router');
      // One written by hand, after some mistakes.
      await press('Add');
      await until('the dialog', inDialog);
      for (const [values, why] of [[{ Name: 'Office', 'MAC address': '02-AA-BB-CC-DD' }, 'MAC address is not valid'], [{ 'MAC address': '03-AA-BB-CC-DD-EE' }, 'MAC address is not valid'],
        [{ 'MAC address': '02-00-00-00-00-01' }, 'already one'], [{ 'MAC address': '02-AA-BB-CC-DD-EE', 'IP address': '192.168.77.256' }, 'IP address is not valid']]) {
        fill(values);
        await press('Add', inDialog);
        await until(`"${why}"`, () => inDialog().innerText.includes(why));
      }
      fill({ 'IP address': '192.168.77.99' });
      await press('Add', inDialog);
      await told('Computer added');
      await until('that it is off', () => rows()[1] === 'Office 192.168.77.99 02:aa:bb:cc:dd:ee no answer');
      await press('Wake', rowOf('Office'));
      await told('Signal sent to Office');
      await until('that it is starting', () => rows()[1].endsWith(' starting…'));
      for (const mac of ['', '02:aa', '02:aa:bb:cc:dd:ee:ff', '00:00:00:00:00:00', 'ff:ff:ff:ff:ff:ff', '02:aa:bb:cc:dd:+e']) {
        if (await board.json('net-wake', mac).then(() => true, () => false)) throw new Error(`${mac} is valid`);
      }
      // At certain times.
      await open('Schedule');
      await until('the jobs', () => document.querySelector('main').innerText.includes('There is nothing to do yet'));
      await press('Add job');
      const action = await until('what to do', () => all('label', inDialog()).find((field) => field.textContent.startsWith('What'))?.querySelector('select'));
      action.value = 'wake';
      action.dispatchEvent(new Event('change', { bubbles: true }));
      const names = await until('the computers', () => all('label', inDialog()).find((field) => field.textContent.startsWith('Computer'))?.querySelector('select'));
      if ([...names.options].map((option) => option.value).join() !== 'The router,Office') throw new Error(`the computers are ${names.innerText}`);
      names.value = 'Office';
      await press('Add', inDialog);
      await told('Job added');
      await press('Do it now', () => all('main tr').find((row) => row.textContent.includes('Turn on Office')));
      await told('Done');
      const wrong = await board.ask('save-cron', [], utf8('0 8 * * *  wake\n')).then(() => null, (error) => error);
      if (!wrong?.message.includes('which computer?')) throw new Error('a job for no computer is saved');
      const { text } = await board.json('cron');
      await board.ask('save-cron', [], utf8(`${text}5 8 * * *  wake Nobody\n`));
      const missing = await board.ask('run-job', [], utf8('5 8 * * *  wake Nobody')).then(() => null, (error) => error);
      if (!missing?.message.includes('not in computers.txt')) throw new Error(`Nobody: ${missing?.message}`);
      await until('that it is missing', () => all('main tr').find((row) => row.textContent.includes('Turn on Nobody'))?.textContent.includes('not in “Wake”'));
      await open('Network');
      await press('Wake', () => document.querySelector('.tabs'));
      await until('the computers', () => rows().length === 2);

      // What is written in the file by hand stays.
      const before = `# mine\n${await file()}`;
      await board.ask('write', ['/computers.txt'], utf8(before));
      await press('Edit', rowOf('Office'));
      await until('the dialog', inDialog);
      fill({ Name: 'the ROUTER' });
      await press('Save', inDialog);
      await until('that the name is taken', () => inDialog().innerText.includes('already one with this name'));
      fill({ Name: 'Living room', 'IP address': '' });
      await press('Save', inDialog);
      await told('Computer saved');
      const jobs = (await board.json('cron')).jobs.map(({ line }) => line).join('|');
      if (jobs !== '0 8 * * *  wake Living room|5 8 * * *  wake Nobody') throw new Error(`the jobs are ${jobs}`);
      await until('the new name', () => rows()[1] === 'Living room 02:aa:bb:cc:dd:ee —');
      await press('Remove', rowOf('The router'));
      await press('Remove', inDialog);
      await told('Computer removed');
      const lines = (await file()).split('\n');
      if (lines.length !== 4 || lines[0] !== '# mine' || !lines[1].startsWith('# MAC') || lines[2] !== '02:aa:bb:cc:dd:ee  -  Living room') throw new Error(`the file is ${lines.join('|')}`);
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
