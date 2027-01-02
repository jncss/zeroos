/** Whether a program, or something that it has started, is running or will be. */
const isActive = ({ state, children }) => ['running', 'held', 'waiting', 'stopping'].includes(state) || children > 0;
/** Stops a program, which takes a moment. */
async function stopProgram(name) {
  await board.json('stop', name);
  for (let i = 0; i < 50; i++) {
    await sleep(100);
    const program = (await board.json('programs')).programs.find((other) => other.name === name);
    if (!program || !isActive(program)) return;
  }
  throw new Error(`${name} does not stop`);
}

/** The program that a path is, or is part of, if it is a text that can be changed: one in Lua. */
function ownerOf(path) {
  const [, folder, file, ...inside] = path.split('/');
  if (folder?.toLowerCase() !== 'programs' || !file || !inside.length && !isScript(file)) return null;
  return file;
}
/** Opens a text of a program in an editor, and starts the program again with the changes. */
async function editProgram(path, text) {
  const file = ownerOf(path), title = path.slice('/programs/'.length);
  const find = async () => (await board.json('programs')).programs.find((program) => program.file.toLowerCase() === file.toLowerCase());
  const program = await find();
  const isOn = program && isActive(program);
  const answer = await editText(title, text, {
    accept: isOn ? 'Save and restart' : 'Save and start', other: 'Save',
    save: async (content, isOnlySaved) => {
      // The board checks those that are a program by themselves.
      await (title === file ? addProgram(file, content) : writeFile(path, content));
      return { isOnlySaved };
    },
  });
  if (!answer) return;
  if (answer.isOnlySaved) return toast(isOn ? `${title} saved. What is running is still the previous one` : `${title} saved`);
  // It may have ended, or started, in the meantime.
  const now = await find();
  if (!now) throw new Error(`${title} saved, but ${file} is not used: there is another program with its name`);
  if (isActive(now)) await stopProgram(now.name);
  await board.json('start', now.name);
  toast(`${title} saved, and ${now.name} has started${isOn ? ' again' : ''}`);
}

function programs(view) {
  view.subtitle('What runs on the board');
  const send = (chosen) => attempt(async () => {
    const wrong = chosen.find(({ name }) => !programName(name));
    if (wrong) throw new Error(`${wrong.name}: programs end in .elf or .lua, and only have letters, digits, - and _. Those with a folder are added with “Add folder”`);
    await upload(null, chosen);
    await refresh();
  });
  const edit = (file) => {
    const path = `/programs/${file}`;
    if (isProject(file)) return void (location.hash = addressOf('files', path));
    attempt(async () => { await editProgram(path, asText(await readFile(path)) ?? ''); await refresh(); });
  };
  view.actions.append(button('Add folder', 'files', () => chooseFolder(async (files) => { await uploadProject(files); await attempt(refresh); })),
    button('Add program', 'plus', () => chooseFiles('.elf,.lua', true, send), 'primary'));
  const list = h('section', { class: 'card' }), tasks = h('div', {});
  const system = card('Tasks of the kernel', h('span', { class: 'muted small' }, 'They cannot be stopped'), tasks);
  const order = h('ol', { class: 'order' });
  const atStart = card('At the start', h('span', { class: 'muted small' }, 'One after another, in this order'), order);
  const rights = h('ul', { class: 'order' });
  const limits = card('What they can use', h('span', { class: 'muted small' }, 'Each change counts from their next start'), rights);
  view.main.append(droppable(list, send), atStart, limits, system);

  let last = null;
  const STATES = { running: 'good', held: 'warn', waiting: 'warn', stopping: 'warn' };
  const act = (action, name, done) => attempt(async () => { await board.json(action, name); await sleep(400); await refresh(); }, done);
  const isStartup = (program) => program.place !== null;
  const inOrder = (all) => all.filter(isStartup).sort((a, b) => a.place - b.place);
  const MAX_DELAY = 3600;
  /** What each list shows. */
  const drawn = new Map();
  /** Draws a list again only if there is something new, and not under the hands of somebody who is using it. */
  const redraw = (list, shape, rows) => {
    if (shape === drawn.get(list) || list.matches(':active')) return;
    const focused = list.contains(document.activeElement) ? document.activeElement.getAttribute('aria-label') : null;
    drawn.set(list, shape);
    list.replaceChildren(...rows());
    if (focused) list.querySelector(`[aria-label="${focused}"]`)?.focus();
  };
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
        drawn.clear();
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
  const PERMISSIONS = { network: 'the network', pins: 'the pins', files: 'the files of others' };
  const setPermission = (what, name, isOn) => choose(`no-${what}`, (all) =>
    [names(all.filter((program) => program.name === name ? !isOn : !program.can[what])), `${name} ${isOn ? 'can' : 'cannot'} use ${PERMISSIONS[what]} from its next start on`]);
  const drawRights = (programs) => {
    limits.classList.toggle('hidden', !programs.length);
    redraw(rights, JSON.stringify(programs.map(({ name, can }) => [name, can])), () => programs.map(({ name, can }) => h('li', {}, h('span', { class: 'name grow' }, name),
      h('div', { class: 'needs small muted' }, Object.entries(PERMISSIONS).map(([what, text]) => h('label', {},
        h('input', { type: 'checkbox', checked: can[what], 'aria-label': `${name} can use ${text}`, onchange: (event) => setPermission(what, name, event.target.checked) }), text))))));
  };
  const needBox = (need, what, program) => h('label', {}, h('input', { type: 'checkbox', checked: program[need], 'aria-label': `${program.name} waits for ${what}`, onchange: (event) => setNeed(need, what, program.name, event.target.checked) }), `waits for ${what}`);
  const drawOrder = (all) => {
    const shape = JSON.stringify(all.map(({ name, place, network, time, delay }) => [name, place, network, time, delay]));
    const focused = document.activeElement;
    const isWriting = order.contains(focused) && focused.type === 'number' && !all.some(({ name, delay }) => focused.name === name && focused.value === String(delay));
    if (isWriting) return;
    const programs = inOrder(all);
    atStart.classList.toggle('hidden', !programs.length);
    redraw(order, shape, () => programs.map((program, i) => {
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
      const isOn = isActive(program);
      const since = { running: `for ${duration(program.seconds)}`, held: `${duration(program.seconds)} so far`, idle: '' }[state] ?? `${duration(program.seconds)} ago`;
      const details = [since, state !== 'held' && program.end, program.failures && `failed ${program.failures} ${program.failures === 1 ? 'time' : 'times'}`, program.children && `with ${program.children} more`];
      return h('tr', {},
        h('td', {}, h('span', { class: 'name' }, name)),
        h('td', {}, badge(state === 'idle' ? 'not started' : state === 'waiting' ? 'starting again' : state === 'held' ? `waiting for ${program.end}` : state, STATES[state] ?? '', state === 'running'),
          h('div', { class: 'muted small' }, details.filter(Boolean).join(' · '))),
        h('td', { class: 'right wide-only' }, isOn ? load('programs', 'name', program) : '—'),
        h('td', { class: 'right wide-only' }, isOn ? size(program.memory) : '—'),
        h('td', {}, h('button', { class: 'switch', type: 'button', role: 'switch', 'aria-checked': isStartup(program), 'aria-label': `${name} starts with the board`, onclick: () => setStartup(name, !isStartup(program)) })),
        h('td', {}, h('div', { class: 'row end' }, (isScript(program.file) || isProject(program.file)) && iconButton('Edit', 'edit', () => edit(program.file)), isOn ? [
          iconButton('Restart', 'restart', () => attempt(async () => { await stopProgram(name); await board.json('start', name); await sleep(300); await refresh(); }, `${name} has started again`)),
          iconButton('Stop', 'stop', () => attempt(async () => { await stopProgram(name); await refresh(); }, `${name} has stopped`)),
        ] : [
          iconButton('Start', 'play', () => act('start', name, `${name} has started`)),
          iconButton(backTitle(program.origin), 'back', () => attempt(async () => { await moveOut(program.file, program.origin); await refresh(); })),
          iconButton('Rename', 'rename', async () => { if (await renameProgram(name)) await attempt(refresh); }),
          iconButton('Remove', 'trash', async () => {
            if (await ask(`Remove ${name}?`, `The program is removed from the card${isStartup(program) ? ', and will not start with the board' : ''}. What it has saved stays.`, 'Remove', 'danger')) {
              attempt(async () => { await board.json('remove-program', name); await refresh(); }, `${name} has been removed`);
            }
          }, 'danger'),
        ])));
    })) : empty('There are no programs on the card.'));
    drawOrder(now.programs);
    drawRights(now.programs);
    tasks.replaceChildren(table([['', 'wide-only'], 'Task', 'State', ['Processor', 'right'], ['In total', 'right wide-only']], now.tasks.map((task) => h('tr', {},
      h('td', { class: 'muted wide-only' }, task.number), h('td', {}, h('span', { class: 'name' }, task.name), task.program && h('span', { class: 'muted' }, ` ${task.program}`)),
      h('td', {}, badge(task.state === 'running' ? `running on core ${task.core}` : task.state, task.state === 'running' ? 'good' : '')),
      h('td', { class: 'right' }, load('tasks', 'number', task)), h('td', { class: 'right muted wide-only' }, duration(task.busy / 1e6))))));
    last = now;
  };
  view.every(2000, refresh);
}
