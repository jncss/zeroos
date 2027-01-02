/** What a backup can have. What does not belong to the others is in the last one. */
const PARTS = [
  { name: 'settings', title: 'Settings', hint: 'With the passwords and the key: keep the file somewhere safe.', has: (path) => path === 'settings.txt' },
  { name: 'schedule', title: 'Schedule', hint: 'What is done at certain times.', has: (path) => path === 'crontab.txt' },
  { name: 'programs', title: 'Programs', hint: 'The .elf and .lua files of the programs folder, and the folders of those in Lua.', has: (path) => path.startsWith('programs/') },
  { name: 'data', title: 'What the programs have saved', hint: 'The data folder.', has: (path) => path.startsWith('data/') },
  { name: 'shared', title: 'Shared files', hint: 'The shared folder. If it is large, it takes long, and may not fit in the memory of the computer.', isExtra: true, has: (path) => path.startsWith('shared/') },
  { name: 'others', title: 'Other files', hint: 'The examples and your own folders. The kernel and the firmware are never included.', isExtra: true, has: () => true },
];
/** Leaves out what is with the programs and is not one of them, which could not be put back. */
function withoutStrays(files) {
  const isMain = ({ path }) => /^programs\/[^/]+\/main\.lua$/i.test(path);
  const projects = new Set(files.filter(isMain).map(({ path }) => path.toLowerCase().split('/')[1]));
  return files.filter(({ path }) => !/^programs\/./i.test(path)
    || (path.split('/').length > 2 ? projects.has(path.toLowerCase().split('/')[1]) : programName(path.slice('programs/'.length))));
}
/** The program that a file belongs to, as it is or as something that it has saved. */
function programOf(path) {
  const [part, name, ...inside] = path.toLowerCase().split('/');
  return part === 'programs' && name ? programName(name)?.toLowerCase() ?? name : part === 'data' && inside.length ? name : null;
}
/** The card does not tell capital letters apart. */
const partOf = (path) => PARTS.find(({ has }) => has(path.toLowerCase())).name;

/** Lets somebody choose among the parts that some files belong to. Directories end in `/`. */
function partChooser(files, hasExtras = false) {
  const boxes = new Map();
  const rows = PARTS.flatMap(({ name, title, hint, isExtra }) => {
    const own = files.filter(({ path }) => partOf(path) === name && !path.endsWith('/'));
    if (!own.length) return [];
    const box = h('input', { type: 'checkbox', checked: !isExtra || hasExtras });
    boxes.set(name, box);
    const total = own.reduce((sum, file) => sum + file.size, 0);
    return h('label', {}, box, h('span', { class: 'grow' }, title, h('span', { class: 'hint' }, hint)), h('span', { class: 'muted small' }, `${plural(own.length, 'file')}, ${size(total)}`));
  });
  return { element: h('div', { class: 'parts' }, rows), chosen: () => files.filter(({ path }) => boxes.get(partOf(path))?.checked) };
}

/** Everything on the card that can be in a backup, with directories before what they have. */
async function listCard() {
  const found = [];
  const walk = async (directory, entries) => {
    // Computers hide there what has been deleted, for example, and the board could not put it back.
    const own = entries.filter(({ name }) => !/^(\.|System Volume Information$)/i.test(name));
    for (const { name, size, date, directory: isDirectory } of own.sort(byName)) {
      const path = `${directory}${name}${isDirectory ? '/' : ''}`;
      found.push({ path, size, date });
      if (isDirectory) await walk(path, await board.json('files', `/${path}`));
    }
  };
  // Not what the board needs to start.
  const isOwn = ({ name, protected: isNeeded }) => !isNeeded || ['settings.txt', 'crontab.txt', 'programs', 'data', 'shared'].includes(name.toLowerCase());
  await walk('', (await board.json('files', '/')).filter(isOwn));
  return withoutStrays(found);
}

/** Downloads some of the files of the card in a single one. */
async function saveBackup(files) {
  const message = progress('Making the backup', true);
  try {
    const zip = zipWriter();
    const total = files.reduce((sum, file) => sum + file.size, 0) || 1;
    let done = 0;
    for (const { path, size, date } of files) {
      message.set(done / total);
      message.label(`Reading ${path}`);
      const content = path.endsWith('/') ? new Uint8Array(0)
        : partOf(path) === 'settings' ? await board.ask('settings') // not those on trial
        : await readFile(`/${path}`, size, (share) => message.set((done + share * size) / total));
      zip.add(path, date, content);
      done += size;
    }
    const name = (status?.network?.name || 'zeroos').split('.')[0];
    const day = status?.local?.slice(0, 10);
    save([name, 'backup', day].filter(Boolean).join('-') + '.zip', zip.end());
  } finally { message.end(); }
}

/** Puts back what somebody chooses of a backup. */
async function restoreBackup(file) {
  const needed = (await board.json('files', '/')).filter((entry) => entry.protected).map(({ name }) => name.toLowerCase());
  const entries = withoutStrays(await readZip(file)).filter(({ path }) => (partOf(path) !== 'others' || !needed.includes(path.split('/')[0].toLowerCase())));
  const isWrong = ({ path }) => path.replace(/\/$/, '').split('/').some((name) => ['', '.', '..'].includes(name) || name.includes('\\'));
  if (entries.some(isWrong) || !entries.some(({ path }) => partOf(path) !== 'others')) throw new Error(`${file.name}: it is not a backup of a board`);
  const chooser = partChooser(entries, true);
  const chosen = await dialog({
    title: 'Restore the backup?', accept: 'Restore',
    content: [h('p', { class: 'muted' }, 'What the card has with the same names is replaced, and the rest stays. The programs that are running and are in the backup start again.'), chooser.element],
    onsubmit() {
      const chosen = chooser.chosen();
      if (!chosen.length) throw new Error('Choose something to restore');
      return chosen;
    },
  });
  if (!chosen) return;

  const message = progress('Checking the backup', true);
  const total = chosen.reduce((sum, { size }) => sum + size, 0) || 1;
  const stopped = [], known = new Set(['']);
  const refused = [];
  let count = 0, settings = null;
  /** Creates a directory of the card, and those it is in, if they are not there. */
  const prepare = async (path) => {
    if (known.has(path)) return;
    const parent = parentOf(path);
    await prepare(parent);
    const there = namesOf(await board.json('files', parent || '/'));
    if (!there.has(path.slice(parent.length + 1).toLowerCase())) await board.json('mkdir', path);
    known.add(path);
  };
  try {
    // Before changing anything.
    let done = 0;
    for (const entry of chosen) {
      message.set(done / total);
      await entry.read();
      done += entry.size;
    }
    // A program could write over what is being put back.
    const names = new Set(chosen.map(({ path }) => programOf(path)));
    for (const program of (await board.json('programs')).programs) {
      if (!names.has(program.name.toLowerCase()) || !isActive(program)) continue;
      message.label(`Stopping ${program.name}`);
      stopped.push(program.name);
      await stopProgram(program.name);
    }
    done = 0;
    /** One that this kernel cannot run does not stop the rest. Returns whether it is there now. */
    const putProgram = async (action) => {
      try { await action(); return true; } catch (error) {
        if (error.kind !== 'refused') throw error;
        refused.push(error.message);
        return false;
      }
    };
    // Those with a folder take their place whole.
    const inFolder = ({ path }) => /^programs\/[^/]+\//i.test(path);
    for (const [name, own] of Map.groupBy(chosen.filter(inFolder), ({ path }) => path.split('/')[1])) {
      const files = own.map((entry) => ({ ...entry, path: entry.path.split('/').slice(2).join('/') })).filter(({ path }) => path);
      const before = done;
      const isThere = await putProgram(() => addProject(name, files, ({ path, size }) => {
        message.label(`Restoring programs/${name}/${path}`);
        const start = done;
        message.set(start / total);
        done += size;
        return (share) => message.set((start + share * size) / total);
      }));
      if (isThere) count += files.filter(({ path }) => !path.endsWith('/')).length;
      done = before + files.reduce((sum, { size }) => sum + size, 0);
    }
    for (const { path, size, read } of chosen.filter((entry) => !inFolder(entry))) {
      message.set(done / total);
      message.label(`Restoring ${path}`);
      const part = partOf(path), full = `/${path.replace(/\/$/, '')}`;
      if (path.endsWith('/')) await prepare(full);
      else if (part === 'settings') settings = decoder.decode(await read());
      else if (part === 'schedule') await board.ask('save-cron', [], await read());
      else {
        const onprogress = (share) => message.set((done + share * size) / total);
        if (part === 'programs') {
          const content = await read();
          if (!await putProgram(() => addProgram(full.split('/').pop(), content, onprogress))) count--;
        } else {
          await prepare(parentOf(full));
          await writeFile(full, await read(), onprogress);
        }
      }
      if (!path.endsWith('/') && part !== 'settings') count++;
      done += size;
    }
  } catch (error) {
    if (count) error.message += `. ${plural(count, 'file')} had already been restored`;
    throw error;
  } finally {
    message.end();
    for (const name of stopped) await attempt(() => board.json('start', name));
  }
  if (count) toast(`${plural(count, 'file')} restored`);
  for (const text of refused) toast(`Not restored: ${text}`, 'bad');
  // The last thing, as the board may restart to try them out.
  if (settings !== null) await saveSettings(decoder.decode(await board.ask('settings')), settings);
}

function backup(view) {
  view.subtitle('A copy of what is yours on the microSD card');
  const list = h('div', {}, h('p', { class: 'muted' }, 'Looking at the card…'));
  let chooser = null;
  const saving = button('Download backup', 'download', () => attempt(async () => {
    const files = chooser.chosen();
    if (!files.length) throw new Error('Choose something to save');
    saving.disabled = true;
    try { await saveBackup(files); } finally { saving.disabled = false; }
  }), 'primary');
  saving.disabled = true;
  const look = async () => {
    chooser = partChooser(await listCard());
    list.replaceChildren(chooser.element);
    saving.disabled = false;
  };
  const restore = async ([file]) => { await attempt(() => restoreBackup(file)); if (!view.isOver) await view.load(look); };
  const zone = droppable(h('div', { class: 'drop' }, icon('backup'), h('strong', {}, 'Drop a backup here'),
    h('span', {}, 'You can choose what to restore before anything changes'), button('Choose file', null, () => chooseFiles('.zip', false, restore))), restore);
  view.main.append(h('div', { class: 'grid' },
    card('Save', null, body(h('div', { class: 'stack' }, list, h('div', {}, saving)))),
    card('Restore', null, body(zone))));
  view.load(look);
}
