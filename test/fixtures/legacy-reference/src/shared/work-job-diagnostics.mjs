// A historical record projection, never an output/cleanup observation. Only
// exact source-owned reasons cross this boundary; renderer text is not shown.
const reasons=new Map([
 ['Cancelled by user','user-cancelled'],
 ['App shutdown interrupted this job','shutdown-interrupted'],
 ['The app stopped before this job started.','previous-app-stopped'],
 ['The app stopped before this job completed. Review it before retrying.','previous-app-stopped'],
 ['Retained render outcome unknown; private output requires recovery.','render-unknown'],
 ['Retained Work runtime qualification is pending or unavailable.','runtime-unavailable'],
 ['Retained renderer unavailable.','runtime-unavailable'],
 ['Source job snapshot changed.','source-changed'],
 ['Saved render revision changed.','source-changed'],
]);
export function projectWorkJobDiagnostics(entry){
 return {
  sourceReason:entry.error===undefined?'not-recorded':typeof entry.error==='string'?(reasons.get(entry.error)??'recorded-other'):'recorded-other',
  uncertaintyRecorded:entry.uncertainOutcome===true,
  persistenceUnconfirmed:entry.persistenceError!==undefined,
  // Existing jobs have no persisted, verifiable private-stage association.
  // Do not follow destination/temp paths, scan random stages, or infer absence.
  privateOutput:'not-inspected',
 };
}
