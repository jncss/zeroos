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
/** Puts a program with the others, from the name of its file. The board checks that it can run it. */
async function addProgram(file, content, onprogress = () => {}) {
  if (content.length <= WHOLE) return void await board.ask('add-program', [file], content);
  // It cannot go at once: it is left somewhere else until it is complete.
  const part = `/${file}.new`;
  await writeFile(part, content, onprogress);
  try {
    await board.json('move-to-programs', part, programName(file), 'replace');
  } catch (error) {
    await board.ask('remove', [part]).catch(() => {});
    throw error;
  }
}
/** Puts a program in Lua with its own folder with the others, in the place of the one there was. Each file has its
 *  `path` in the folder, and `read`. */
async function addProject(name, files, onfile = () => {}) {
  // The board takes it from there once it is complete.
  const place = `/tmp/${name}.new`, made = new Set();
  const clear = () => board.ask('remove', [place]).catch(() => {});
  const makeFolder = async (path) => {
    if (made.has(path.toLowerCase())) return;
    if (path) await makeFolder(parentOf(`/${path}`).slice(1));
    await board.json('mkdir', path ? `${place}/${path}` : place);
    made.add(path.toLowerCase());
  };
  await clear();
  try {
    await makeFolder('');
    for (const file of files) {
      const onprogress = onfile(file);
      if (file.path.endsWith('/')) { await makeFolder(file.path.slice(0, -1)); continue; }
      await makeFolder(parentOf(`/${file.path}`).slice(1));
      await writeFile(`${place}/${file.path}`, await file.read(), onprogress);
    }
    await board.json('move-to-programs', place, name, 'replace');
  } catch (error) {
    await clear();
    throw error;
  }
}
/** The name of a program, from that of its file, or nothing if it cannot be one. */
const programName = (file) => file.match(/^([\w-]{1,32})\.(?:elf|lua)$/i)?.[1];
/** Whether a program is a text, which can be changed here. */
const isScript = (file) => /\.lua$/i.test(file);
/** Whether it has a folder instead of a file. */
const isProject = (file) => !file.includes('.');
/** Sends some files to a directory or, without it, some programs. Returns how many have arrived. */
async function upload(directory, files) {
  const arrived = [];
  const message = progress('', true);
  for (const file of files) {
    const isDone = await attempt(async () => {
      message.set(0); // those that come after a cancelled one are not sent
      message.label(`Sending ${file.name}`);
      const content = new Uint8Array(await file.arrayBuffer());
      if (directory === null) await addProgram(file.name, content, message.set);
      else await writeFile(`${directory}/${file.name}`, content, message.set);
    });
    if (isDone) arrived.push(file.name);
    else if (message.isCancelled) break;
  }
  message.end();
  if (arrived.length) toast(arrived.length === 1 ? `${arrived[0]} is on the card` : `${arrived.length} files are on the card`);
  return arrived.length;
}
/** Sends a folder that has been chosen whole, as a program. */
async function uploadProject(files) {
  const message = progress('', true);
  const own = files.map((file) => ({ file, path: file.webkitRelativePath.split('/').slice(1).join('/'), read: async () => new Uint8Array(await file.arrayBuffer()) }))
    // Such as those of Git.
    .filter(({ path }) => !path.split('/').some((part) => part.startsWith('.')));
  const name = files[0].webkitRelativePath.split('/')[0];
  await attempt(async () => {
    try {
      if (!/^[\w-]{1,32}$/.test(name)) throw new Error(`${name}: the folder of a program only has letters, digits, - and _ in its name`);
      if (!own.some(({ path }) => path.toLowerCase() === 'main.lua')) throw new Error(`${name}: main.lua is missing, which is what runs`);
      await addProject(name, own, ({ path }) => { message.set(0); message.label(`Sending ${path}`); return message.set; });
    } finally { message.end(); }
  }, `${name} is on the card, with ${plural(own.length, 'file')}`);
}
function chooseFolder(action) {
  const input = h('input', { type: 'file', webkitdirectory: true, onchange: () => input.files.length && action([...input.files]) });
  input.click();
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
