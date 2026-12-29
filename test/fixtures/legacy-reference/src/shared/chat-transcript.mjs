// Original Electron export. The native exporter in chat_transcript.rs preserves this format.
export function exportTranscript(state) {
 const task = state.task;
 if (!task) throw Error('Open a chat to export it.');
 let first = true;
 const messages = (task.messages ?? []).filter(message => {
  if (message.role === 'system') return false;
  if (first && message.role === 'user') {
   first = false;
   if (message.text === task.request) return false;
  }
  return true;
 });
 const sections = messages.map(message => `## ${message.role === 'user' ? 'You' : 'Muse'}\n\n${message.text}`);
 return `# ${task.title}\n\n## You\n\n${task.request}\n\n${sections.join('\n\n')}\n`;
}
