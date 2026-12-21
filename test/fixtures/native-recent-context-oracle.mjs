// Disposable, deterministic source oracle for the native saved-excerpt model.
import { prepareRecentContext, validateRecentContext } from '../../src/controller/recent-context.mjs';

const session = 'saved-session';
const task = {
  id: 'task', projectId: 'project',
  contextCompactions: [{ sessionId: session, itemId: 'compact', revision: 4, status: 'compacted' }],
  messages: Array.from({ length: 12 }, (_, i) => ({
    id: `m${i}`, role: i % 2 ? 'assistant' : 'user',
    text: i === 10 ? '🌙 quoted "text"\n'.repeat(1300) : `message ${i} Ω`,
    ...(i === 9 ? { turnId: 'old-turn' } : {}),
  })),
  runs: [{ promptId: 'old-turn', status: 'failed' }],
};
const cases = [2, 4, 8].map(count => ({ count, capsule: prepareRecentContext(task, session, count) }));
for (const { capsule } of cases) validateRecentContext(capsule, task, session);
const noRuns = { ...task };
delete noRuns.runs;
const withoutRuns = prepareRecentContext(noRuns, session, 4);
process.stdout.write(JSON.stringify({ task, session, cases, noRuns, withoutRuns }));
