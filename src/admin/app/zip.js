/* ---------- ZIP files, which any computer can open ---------- */

const CHECKSUMS = Int32Array.from({ length: 256 }, (_, byte) => {
  for (let i = 0; i < 8; i++) byte = byte & 1 ? byte >>> 1 ^ 0xedb88320 : byte >>> 1;
  return byte;
});
/** CRC-32 */
function checksum(content) {
  let sum = -1;
  for (const byte of content) sum = CHECKSUMS[(sum ^ byte) & 255] ^ sum >>> 8;
  return ~sum >>> 0;
}

/** Numbers with the lowest byte first. Each one goes with how many bytes it takes up. */
const little = (...numbers) => Uint8Array.from(numbers.flatMap(([number, count]) =>
  Array.from({ length: count }, (_, i) => number / 2 ** (8 * i) & 255)));
const LOCAL = 0x04034b50, CENTRAL = 0x02014b50, END = 0x06054b50;
const END_SIZE = 22, MAX_COMMENT = 65535;
/** What the format can count without extensions. */
const MAX_ZIP = 2 ** 32 - 1, MAX_ENTRIES = 65535;

/** `date` is as the board gives it. */
function zipDate(date) {
  const [year, month, day, hour, minute, second] = date.match(/\d+/g)?.map(Number) ?? [1980, 1, 1];
  return [[(hour ?? 0) << 11 | (minute ?? 0) << 5 | (second ?? 0) >> 1, 2], [year - 1980 << 9 | month << 5 | day, 2]];
}

/** Makes a file piece by piece, without compression. Directories end in `/`. */
function zipWriter() {
  const parts = [], central = [];
  let position = 0, count = 0;
  return {
    add(path, date, content) {
      const name = utf8(path);
      const common = little([20, 2], [0x0800, 2], [0, 2], ...zipDate(date), [checksum(content), 4], [content.length, 4], [content.length, 4], [name.length, 2], [0, 2]);
      central.push(little([CENTRAL, 4], [20, 2]), common, little([0, 2], [0, 2], [0, 2], [path.endsWith('/') ? 0x10 : 0, 4], [position, 4]), name);
      // As blobs, the browser does not need to have them in memory.
      parts.push(new Blob([little([LOCAL, 4]), common, name, content]));
      position += parts.at(-1).size;
      if (++count > MAX_ENTRIES || position > MAX_ZIP) throw new Error('It is too much for a single file');
    },
    end() {
      const index = new Blob(central);
      return new Blob([...parts, index, little([END, 4], [0, 2], [0, 2], [count, 2], [count, 2], [index.size, 4], [position, 4], [0, 2])]);
    },
  };
}

/** What a file has: path, size and `read()` of each entry. Also if another program has made it. */
async function readZip(file) {
  const view = async (start, end) => new DataView(await file.slice(start, end).arrayBuffer());
  const wrong = () => new Error(`${file.name}: it is not a ZIP file, or it is damaged`);
  const start = Math.max(0, file.size - END_SIZE - MAX_COMMENT);
  const tail = await view(start, file.size);
  let end = tail.byteLength - END_SIZE;
  while (end >= 0 && tail.getUint32(end, true) !== END) end--;
  if (end < 0) throw wrong();
  const count = tail.getUint16(end + 10, true), first = tail.getUint32(end + 16, true);
  const index = await view(first, first + tail.getUint32(end + 12, true));
  const entries = [];
  for (let i = 0, at = 0; i < count; i++) {
    if (at + 46 > index.byteLength || index.getUint32(at, true) !== CENTRAL) throw wrong();
    const [flags, method] = [8, 10].map((place) => index.getUint16(at + place, true));
    const [sum, packed, size] = [16, 20, 24].map((place) => index.getUint32(at + place, true));
    const [nameSize, extraSize, commentSize] = [28, 30, 32].map((place) => index.getUint16(at + place, true));
    const position = index.getUint32(at + 42, true);
    if (at + 46 + nameSize > index.byteLength) throw wrong();
    const path = decoder.decode(new Uint8Array(index.buffer, at + 46, nameSize));
    at += 46 + nameSize + extraSize + commentSize;
    const read = async () => {
      if (flags & 1 || method && method !== 8) throw new Error(`${path}: it is encrypted, or compressed in an unusual way`);
      const header = await view(position, position + 30);
      if (header.byteLength < 30 || header.getUint32(0, true) !== LOCAL) throw wrong();
      const from = position + 30 + header.getUint16(26, true) + header.getUint16(28, true);
      const raw = file.slice(from, from + packed);
      const content = new Uint8Array(await (method ? new Response(raw.stream().pipeThrough(new DecompressionStream('deflate-raw'))) : raw).arrayBuffer().catch(() => { throw wrong(); }));
      if (content.length !== size || checksum(content) !== sum) throw new Error(`${path}: it is damaged`);
      return content;
    };
    entries.push({ path, size, read });
  }
  return entries;
}
