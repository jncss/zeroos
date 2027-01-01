/* ---------- Views ---------- */

const history = { cpu: [], memory: [], heat: [] };
let about = null, status = null, storage = null, lastCores = null;

async function refreshStatus() {
  const now = await board.json('status');
  if (lastCores && now.uptime > lastCores.uptime) {
    const elapsed = (now.uptime - lastCores.uptime) * 1000;
    now.load = now.cores.map((busy, i) => Math.max(0, Math.min(1, (busy - lastCores.cores[i]) / elapsed)));
    history.cpu.push(now.load.reduce((sum, load) => sum + load, 0) / now.load.length);
  } else if (lastCores) {
    // It has restarted.
    for (const list of Object.values(history)) list.length = 0;
    about = null;
  }
  lastCores = now;
  history.memory.push(1 - now.memory_free / now.memory_total);
  if (now.temperature) history.heat.push(now.temperature / 1000);
  for (const list of Object.values(history)) if (list.length > 60) list.shift();
  status = now;
}

const VIEWS = {
  overview: { title: 'Overview', icon: 'overview', build: overview },
  programs: { title: 'Programs', icon: 'programs', build: programs },
  schedule: { title: 'Schedule', icon: 'schedule', build: schedule },
  files: { title: 'Files', icon: 'files', build: files },
  // It is opened from the files, and is not in the menu.
  database: { title: 'Database', parent: 'files', build: database },
  wifi: { title: 'Wi-Fi', icon: 'wifi', build: wifi },
  network: { title: 'Network', icon: 'network', build: networkTools },
  settings: { title: 'Settings', icon: 'settings', build: settings },
  update: { title: 'Update', icon: 'update', build: update },
  backup: { title: 'Backup', icon: 'backup', build: backup },
  console: { title: 'Console', icon: 'console', build: terminal },
  logs: { title: 'Logs', icon: 'logs', build: logs },
};
