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
      // The kernel does not let anything be put in these, and a folder does not fit in itself.
      && !['/system', '/programs'].includes(`${path}/${entry.name}`.toLowerCase()) && !(path === from && entries.some(({ name }) => name === entry.name)));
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
const isPrograms = (path) => /^\/programs\/?$/i.test(path);
/** Programs only run from their directory, which is not like the others: see `check_target` in src/admin/files.rs. */
const canBeProgram = (path, { name, directory, project }) => !/^\/programs(\/|$)/i.test(path) && (directory ? project && /^[\w-]{1,32}$/.test(name) : programName(name));
async function moveToPrograms(path, { name, directory }) {
  const repeated = namesOf(await board.json('files', '/programs')).has(name.toLowerCase());
  if (!await askToReplace(repeated ? [name] : [])) return;
  await board.json('move-to-programs', `${path}/${name}`, directory ? name : programName(name), repeated ? 'replace' : '');
  toast(`${name} is now in programs`);
}
const backTitle = (origin) => origin ? `Move back to ${origin}` : 'Move to another folder';
/** Takes a program to the folder where it was before or, if it is not known, to the one that is chosen. */
async function moveOut(file, origin) {
  const name = file.replace(/\.\w+$/, '');
  const program = (await board.json('programs')).programs.find((other) => other.name.toLowerCase() === name.toLowerCase());
  const isRunning = program && isActive(program);
  if (isRunning && !await ask(`Move ${name} to ${origin || 'another folder'}?`, 'It is running, and has to stop first.', 'Stop and move')) return;
  const go = async (target) => {
    const repeated = namesOf(await board.json('files', target || '/')).has(file.toLowerCase());
    if (repeated && isProject(file)) throw new Failure('refused', `${target || 'microSD'} already has ${file}: remove it or give it another name first`);
    if (!await askToReplace(repeated ? [file] : [])) return false;
    if (isRunning) await stopProgram(program.name);
    await board.json('move-from-programs', name, target, repeated ? 'replace' : '');
    toast(`${file} is now in ${target || 'microSD'}`);
  };
  if (origin) return void await go(origin === '/' ? '' : origin);
  const chooser = folderChooser('/programs', []);
  if (await chooser.go('')) await dialog({ title: `Move ${name}`, accept: 'Move here', content: chooser.content, onsubmit: () => go(chooser.path) });
}
const renameProgram = (name) => askText('Rename', 'New name', name, 'Rename', async (newName) => {
  await board.json('rename-program', name, newName);
  toast(`${name} is ${newName} now`);
});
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
  const send = async (sent) => {
    if (isPrograms(path)) return toast('Programs are added in “Programs”', 'bad');
    await upload(path, sent);
    refresh();
  };
  view.subtitle('What is on the microSD card');
  const actions = [
    button('New folder', 'plus', async () => { if (await askText('New folder', 'Name', '', 'Create', (name) => board.json('mkdir', `${path}/${name}`))) refresh(); }),
    button('New file', 'plus', async () => {
      let file;
      const check = async (name) => {
        if (!name || name.includes('/')) throw new Failure('refused', 'A name cannot have a /');
        if (namesOf(await board.json('files', path || '/')).has(name.toLowerCase())) throw new Failure('refused', `There is already something called ${name}`);
        file = name;
      };
      if (!await askText('New file', 'Name', '', 'Write it', check)) return;
      const full = `${path}/${file}`;
      if (await editText(file, '', { save: (content) => writeFile(full, content) })) { toast(`${file} saved`); refresh(); }
    }),
    button('New database', 'plus', async () => {
      let file;
      const create = (name) => board.json('db-create', file = `${path}/${name.includes('.') ? name : `${name}.db`}`);
      if (await askText('New database', 'Name', '', 'Create', create)) location.hash = addressOf('database', file);
    }),
    button('Upload', 'update', () => chooseFiles('', true, send), 'primary')];
  view.actions.append(...actions);
  const hint = h('p', { class: 'muted hint-line hidden' }, 'Programs are added, renamed and removed in ', h('a', { href: '#programs' }, 'Programs'), '. Those in Lua can be changed here, by pressing their name.');
  view.main.append(droppable(h('section', { class: 'card' }, h('header', {}, crumbs, copyChosen, moveChosen, room), hint, list), send));

  const go = (to) => { path = to; window.history.replaceState(null, '', `#files${path}`); refresh(); };
  const edit = (entry) => attempt(async () => {
    const full = `${path}/${entry.name}`;
    const content = entry.size > WHOLE ? await board.ask('read', [full, 0]) : await readFile(full);
    if (isDatabase(content) && !entry.protected) return void (location.hash = addressOf('database', full));
    const text = entry.size > WHOLE ? null : asText(content);
    if (text === null) return void download(full, entry.size);
    if (ownerOf(full)) { await editProgram(full, text); return void refresh(); }
    if (entry.protected) {
      const { element } = editor(entry.name, text, { readonly: true });
      return void await dialog({ title: entry.name, isWide: true, accept: 'Download', content: [h('p', { class: 'muted' }, 'Protected: it can only be read.'), element], onsubmit: () => save(entry.name, utf8(text)) });
    }
    if (await editText(entry.name, text, { save: (content) => writeFile(full, content) })) {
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
    for (const action of actions) action.classList.toggle('hidden', isPrograms(path));
    hint.classList.toggle('hidden', !isPrograms(path));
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
          entry.protected && h('span', { class: 'muted row', title: isPrograms(path) ? 'It is changed in “Programs”' : ownerOf(full) ? 'It is what runs: it can be changed, but not removed' : 'The board needs it: it cannot be changed from here' }, icon('lock')))),
        h('td', { class: 'right wide-only' }, entry.directory ? '—' : size(entry.size)),
        h('td', { class: 'muted wide-only' }, entry.date.slice(0, 16) || '—'),
        h('td', {}, h('div', { class: 'row end' },
          !entry.protected && canBeProgram(path, entry) && iconButton('Move to programs', 'programs', () => attempt(async () => { await moveToPrograms(path, entry); refresh(); })),
          isPrograms(path) && entry.protected && iconButton(backTitle(entry.origin), 'back', () => attempt(async () => { await moveOut(entry.name, entry.origin); refresh(); })),
          !entry.directory && iconButton('Download', 'download', () => download(full, entry.size)),
          !entry.directory && iconButton('Copy', 'copy', () => copy([entry])),
          !entry.protected && !isPrograms(path) && iconButton('Rename', 'rename', async () => { if (await askText('Rename', 'New name', entry.name, 'Rename', (name) => board.json('rename', full, `${path}/${name}`))) refresh(); }),
          !entry.protected && iconButton('Move', 'move', () => move([entry])),
          !entry.protected && iconButton('Remove', 'trash', async () => {
            const text = entry.directory ? 'The folder is removed with everything it has.' : 'It cannot be undone.';
            if (await ask(`Remove ${entry.name}?`, text, 'Remove', 'danger') && await attempt(() => board.json('remove', full), `${entry.name} has been removed`)) refresh();
          }, 'danger'))));
    });
    if (path) rows.unshift(h('tr', {}, h('td', { class: 'check wide-only' }), h('td', { colspan: 4 }, upRow(path, go))));
    list.replaceChildren(table([['', 'check wide-only'], 'Name', ['Size', 'right wide-only'], ['Modified', 'wide-only'], ''], rows), ...(entries.length ? [] : [empty(isPrograms(path) ? 'There are no programs' : 'This folder is empty. Drop files here to send them.')]));
    storage = await board.json('storage');
    room.textContent = `${size(storage.free)} free of ${size(storage.size)}`;
  });
  refresh();
}
