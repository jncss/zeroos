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
