/** As in src/update.rs. */
const KERNEL_SIZE = 1.5 * 1024 * 1024;

function update(view) {
  view.subtitle('The kernel and the programs');
  const state = h('div', {});
  const list = h('div', {});
  const send = async (chosen) => {
    const kernel = chosen.find(({ name }) => /\.img$/i.test(name));
    const own = chosen.filter(({ name }) => programName(name));
    if (!kernel && !own.length) return toast('Choose kernel8.img, programs that end in .elf or .lua, or both', 'bad');
    const what = [kernel && `the kernel (${size(kernel.size)})`, own.length && `${own.length} ${own.length === 1 ? 'program' : 'programs'}`].filter(Boolean).join(' and ');
    if (!await ask('Update the board?', `This installs ${what}. ${kernel ? 'The board restarts to try out the new kernel and, if this page cannot connect again, goes back to the previous one after 3 minutes.' : 'Those that are running start again.'}`, 'Update')) return;
    await attempt(async () => {
      if (kernel) {
        if (kernel.size > KERNEL_SIZE) throw new Error(`A kernel cannot take up more than ${size(KERNEL_SIZE)}`);
        const message = progress('Sending the kernel');
        message.set(.4);
        let answer;
        try { answer = JSON.parse(decoder.decode(await board.ask('install', [], new Uint8Array(await kernel.arrayBuffer())))); } finally { message.end(); }
        if (answer.new) await waitForTrial('kernel');
        toast(answer.new ? 'The new kernel works, and is now the usual one' : 'The board already had this kernel');
      }
      if (own.length && await upload(null, own)) {
        const { programs: all } = await board.json('programs');
        for (const { name, file: current, state: how } of all) {
          if (how !== 'running' || !own.some((file) => file.name.toLowerCase() === current.toLowerCase())) continue;
          await stopProgram(name);
          await board.json('start', name);
        }
      }
    });
    show();
  };
  const zone = droppable(h('div', { class: 'drop' }, icon('update'), h('strong', {}, 'Drop kernel8.img and programs here'),
    h('span', {}, '“make” leaves them in build/, build/programs/ and build/examples/'), button('Choose files', null, () => chooseFiles('.img,.elf,.lua', true, send), 'primary')), send);
  view.main.append(card('Install', null, body(zone)), h('div', { class: 'grid' }, card('Kernel', null, body(state)), card('How it works', null, body(list))));
  list.append(h('p', { class: 'muted' }, 'The card has room for two kernels. The new one takes the place of the one that is not used, and the board tries it out only once. If it hangs, fails or cannot be reached, the board goes back to the previous one by itself. The firmware of the Raspberry Pi has to be copied to the card by hand.'));
  view.onstatus = () => state.replaceChildren(pairs([
    ['Version', about?.version], ['State', status.trial.active ? badge(`new ${status.trial.subject} on trial`, 'warn') : badge('usual', 'good')],
    ['Last error', status.trial.error || 'none'],
  ]));
  view.load(async () => { about ??= await board.json('about'); if (status) view.onstatus(); });
}
