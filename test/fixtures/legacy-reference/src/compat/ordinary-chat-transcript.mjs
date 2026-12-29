import {createHash, randomUUID} from 'node:crypto';

// The selected task still belongs to the controller. Only raw visible text is
// transferred. The Rust exporter owns Markdown layout and the final output cap.
const sourceLimit = 32 * 1024 * 1024 + 16;
const chunk = 24 * 1024;
const hash = bytes => createHash('sha256').update(bytes).digest('hex');
const keys = (obj, expected) => obj && typeof obj === 'object' && !Array.isArray(obj)
 && Object.keys(obj).sort().join(',') === expected;

function taskText(task) {
 const title = String(task.title), prompt = String(task.request);
 const messages = task.messages ?? [];
 let length = 8 + Buffer.byteLength(title) + Buffer.byteLength(prompt);
 // The prompt may also be present as the first user message. Bound the
 // complete transfer before allocating, even when the source is oversized.
 for (const message of messages) {
  if (message.role === 'system') continue;
  length += 5 + Buffer.byteLength(String(message.text));
  if (length > sourceLimit) throw Error('The selected transcript is too large.');
 }
 if (length > sourceLimit) throw Error('The selected transcript is too large.');
 const data = Buffer.alloc(length);
 let offset = 0;
 function field(text) {
  const size = Buffer.byteLength(text);
  data.writeUInt32LE(size, offset);
  offset += 4;
  offset += data.write(text, offset, size, 'utf8');
 }
 field(title);
 field(prompt);
 for (const message of messages) {
  if (message.role === 'system') continue;
  // Preserve original JS equality before UTF-8 replaces unpaired surrogates.
  const role = message.role !== 'user' ? 0 : message.text === task.request ? 2 : 1;
  data[offset++] = role;
  field(String(message.text));
 }
 return data;
}

export function createTranscriptReader({source, current, revision}) {
 let active, timer;
 function clear() {
  clearTimeout(timer);
  active?.bytes.fill(0);
  active = undefined;
 }
 function reject() { throw Error('The selected transcript is unavailable.'); }
 async function request(input) {
  await current();
  const selected = source.readCodeSelection();
  const matches = row => row && selected.selection === row.selection
   && selected.target?.projectId === row.projectId && selected.target?.taskId === row.taskId;
  if (input?.phase === 'begin') {
   if (!keys(input, 'phase,projectId,selection,taskId') || !matches(input)) reject();
   const task = source.getState().task;
   if (!task || task.id !== input.taskId || task.projectId !== input.projectId) reject();
   const bytes = taskText(task);
   clear();
   active = {...input, id: randomUUID(), bytes, offset: 0, version: revision()};
   timer = setTimeout(clear, 60000);
   timer.unref?.();
   return {id: active.id, bytes: bytes.length, sha256: hash(bytes), format: 'task-text-v1'};
  }
  if (!active || !matches(active) || active.version !== revision() || input?.id !== active.id) reject();
  if (input.phase === 'read' && keys(input, 'id,offset,phase') && input.offset === active.offset && active.offset < active.bytes.length) {
   const start = active.offset;
   active.offset = Math.min(start + chunk, active.bytes.length);
   timer.refresh();
   return {offset: start, data: active.bytes.subarray(start, active.offset).toString('base64')};
  }
  if (input.phase === 'finish' && keys(input, 'id,phase') && active.offset === active.bytes.length) {
   clear();
   return {finished: true};
  }
  reject();
 }
 return {request, clear};
}
