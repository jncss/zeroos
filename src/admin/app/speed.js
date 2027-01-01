/* ---------- Speed between the board and this browser ---------- */

const megabits = (bytes, ms) => bytes * 8 / 1000 / ms;

function speedTool(view) {
  const PIECE = 1 << 20, MEASURE_MS = 5000;
  /** Each one sends a piece and gives how long it has been on its way, without what comes before and after. */
  const WAYS = [
    ['From the board', async () => (await board.exchange('download-test', [PIECE])).time],
    ['To the board', async () => Number(decoder.decode(await board.ask('upload-test', [], new Uint8Array(PIECE))))],
  ];
  const holder = h('div', { class: 'stack' });
  const about = h('p', { class: 'muted' }, 'It sends data between the board and this device for about 15 seconds. If this device also uses the Wi-Fi, both share it, and the result is lower.');
  toolForm(view, 'Measure', 'play', [about], async (isOver) => {
    const results = WAYS.map(([name]) => ({ name, bytes: 0, time: 0, pieces: [] }));
    const signal = (await board.json('status')).wifi?.signal;
    const draw = (running) => {
      if (view.isOver) return;
      const most = Math.max(10, ...results.flatMap(({ pieces }) => pieces));
      holder.replaceChildren(...results.filter(({ bytes, name }) => bytes || name === running).map(({ name, bytes, time, pieces }) => card(name, name === running && h('span', { class: 'spinner' }),
        bytes > 0 && figures([['Speed', `${megabits(bytes, time).toFixed(1)} Mbit/s`], ['In a second', size(bytes / time * 1000)], ['Sent', size(bytes)], signal && ['Wi-Fi signal', `${signal} dBm`]].filter(Boolean)),
        pieces.length > 1 ? chart(pieces, most) : empty('Measuring…'))));
    };
    for (const [index, [name, send]] of WAYS.entries()) {
      const result = results[index], end = Date.now() + MEASURE_MS;
      draw(name);
      do {
        // The clock of the board has steps of a millisecond.
        const time = Math.max(1, await send());
        result.bytes += PIECE;
        result.time += time;
        result.pieces.push(megabits(PIECE, time));
        draw(name);
      } while (!isOver() && (Date.now() < end || result.pieces.length < 2));
      draw();
      if (isOver()) break;
    }
  });
  view.main.append(holder);
}
