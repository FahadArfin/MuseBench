import {DatabaseSync} from 'node:sqlite';
import {createRunChangeStore} from '../../src/controller/run-changes.mjs';

// Run the original change ledger against two independently captured snapshots.
// Read the persisted row to retain its full per-file diff.
export function originalChange({taskId,runId,root,before,after}){
 const db=new DatabaseSync(':memory:');
 try {
  const store=createRunChangeStore(db);
  store.begin({taskId,runId,root,snapshot:before});
  store.finish(taskId,runId,after,root);
  return JSON.parse(db.prepare('SELECT json FROM run_changes WHERE task_id=? AND run_id=?').get(taskId,runId).json);
 } finally {db.close();}
}
