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
/** Puts a program with the others. The board checks that it can run it. */
async function addProgram(name, content, onprogress = () => {}) {
  if (content.length <= WHOLE) return void await board.ask('add-program', [name], content);
  // It cannot go at once: it is left somewhere else until it is complete.
  const part = `/${name}.elf.new`;
  await writeFile(part, content, onprogress);
  try {
    await board.json('move-to-programs', part, name, 'replace');
  } catch (error) {
    await board.ask('remove', [part]).catch(() => {});
    throw error;
  }
}
/** The name of a program, from that of its file, or nothing if it cannot be one. */
const programName = (file) => file.match(/^([\w-]{1,32})\.elf$/i)?.[1];
/** Sends some files to a directory or, without it, some programs. Returns how many have arrived. */
async function upload(directory, files) {
  const arrived = [];
  const message = progress('', true);
  for (const file of files) {
    const isDone = await attempt(async () => {
      message.set(0); // those that come after a cancelled one are not sent
      message.label(`Sending ${file.name}`);
      const content = new Uint8Array(await file.arrayBuffer());
      if (directory === null) await addProgram(programName(file.name), content, message.set);
      else await writeFile(`${directory}/${file.name}`, content, message.set);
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
