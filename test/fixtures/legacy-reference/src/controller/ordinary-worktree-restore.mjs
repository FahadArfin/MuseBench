// Private controller-queue fence for an already reviewed, managed worktree.
// This is not a grant or a filesystem operation. The caller must retain the
// original owner/lease and supply the actual current inventory and Git common
// directory from the source; renderer-supplied paths are never authority.
import path from 'node:path';
import {codeError} from '../shared/native-code-protocol.mjs';

const stale=()=>{throw codeError('stale','Reload the selected managed worktree before restoring it.');};
const sameTarget=(a,b)=>!!a&&!!b&&a.projectId===b.projectId&&a.taskId===b.taskId;
const validId=value=>typeof value==='string'&&/^[a-f0-9-]{36}$/.test(value);

export async function assertOrdinaryWorktreeRestore({params,review,selection,inventory,storageRoot,commonRoot,authorizeDirectory,assertLease}) {
 if(!review||typeof review.assertCurrent!=='function'||typeof authorizeDirectory!=='function'||typeof assertLease!=='function'||!params||!inventory)stale();
 if(review.assertCurrent()!==true||assertLease()!==true||!sameTarget(selection?.target,review.owner)||!sameTarget(params.target,review.owner)||selection.selection!==review.selection||params.expected?.selection!==review.selection||params.projectId!==review.owner.projectId||!validId(params.id))stale();
 if(typeof storageRoot!=='string'||!path.isAbsolute(storageRoot)||typeof commonRoot!=='string'||!path.isAbsolute(commonRoot)||review.commonRoot!==commonRoot||review.storageRoot!==storageRoot||inventory.head!==review.head||inventory.branch!==review.branch||inventory.dirty!==review.dirty)stale();
 const original=review.items?.find(row=>row.id===params.id),current=inventory.items?.find(row=>row.id===params.id);
 if(!original||!current||JSON.stringify(current)!==JSON.stringify(original)||current.status!=='archived'||current.available!==true||current.locked===true||typeof current.archiveCommit!=='string'||!/^[a-f0-9]{40}(?:[a-f0-9]{24})?$/.test(current.archiveCommit))stale();
 const parts=path.relative(storageRoot,current.path??'').split(path.sep);
 if(parts.length!==2||!/^[a-f0-9]{64}$/.test(parts[0])||parts[1]!==params.id||path.join(storageRoot,...parts)!==current.path)stale();
 // A linked Git common directory can redirect ref and metadata writes outside
 // the selected project. The private owner must admit both it and the exact
 // managed directory; a selected root string alone is insufficient.
 for(const root of [storageRoot,commonRoot,current.path])if(await authorizeDirectory(root)!==root)stale();
 if(review.assertCurrent()!==true||assertLease()!==true)stale();
 return Object.freeze({id:current.id,path:current.path,archiveCommit:current.archiveCommit});
}
