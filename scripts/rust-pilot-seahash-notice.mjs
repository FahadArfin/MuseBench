import {readFile} from 'node:fs/promises';
import path from 'node:path';
import {createHash} from 'node:crypto';

// Only the publisher's merged, notice-only successor of this locked archive.
const directory='docs/validation/rust-gpui/licenses/evidence/seahash-4.1.0';
const release='94b632aeac099031c373599313d5b5f0acbbaec0',notice='3088c5c912b70b586d27bf553fbe964e025a2c89',merge='74c02182146d1edd7c91a9e6eddefc7390682a70';
const pins={'LICENSE':'23f18e03dc49df91622fe2a76176497404e46ced8a715d9d2b67a7446571cca3','release-tree.json':'cfbb13c0a4cbd61b9acef27f6b84841cdec2156eed0332d5e8c355d105487d15','notice-tree.json':'7aa0b4493d7dd143e0d3950ccb7ca0626ccbd2d257e8ce06ab7b1627d9728bd9','notice-commit.json':'88070d5450f14766fa88c06ea0d0f82f6ae5ae5a8e16d0a596b6645d638052d3','merge-commit.json':'58d935ba1eab02f899d0084609e03e4cccebe6830be58618bb5db9840942ea6f'};
const digest=b=>createHash('sha256').update(b).digest('hex');
const blob=b=>createHash('sha1').update(`blob ${b.length}\0`).update(b).digest('hex');
export async function reviewedSeahashNotice(root,pkg,{noLink}={}){
 if(pkg.name!=='seahash'||pkg.version!=='4.1.0'||pkg.source!=='registry+https://github.com/rust-lang/crates.io-index'||pkg.checksum!=='1c107b6f4780854c8b126e228ea8869f4d7b71260f962fefb57b996b8959ba6b'||pkg.archiveSha256!==pkg.checksum||pkg.vcsRevision!==release||pkg.vcsPath!==''||pkg.repository!=='https://gitlab.redox-os.org/redox-os/seahash')throw Error('Unreviewed seahash identity.');
 const files={};for(const [name,pin] of Object.entries(pins)){const file=path.join(root,directory,name);if(noLink)await noLink(file);const bytes=await readFile(file);if(digest(bytes)!==pin)throw Error('Reviewed seahash evidence changed.');files[name]=bytes;}
 const old=JSON.parse(files['release-tree.json']),next=JSON.parse(files['notice-tree.json']),commit=JSON.parse(files['notice-commit.json']),merged=JSON.parse(files['merge-commit.json']);
 if(!Array.isArray(old)||!Array.isArray(next)||old.length!==17||next.length!==18||commit.id!==notice||JSON.stringify(commit.parent_ids)!==JSON.stringify([release])||merged.id!==merge||JSON.stringify(merged.parent_ids)!==JSON.stringify([release,notice])||merged.committer_name!=='Jeremy Soller')throw Error('Reviewed seahash successor or merge mismatch.');
 const tree=rows=>{const m=new Map();for(const row of rows){if(!row.path||m.has(row.path))throw Error('Duplicate source tree path.');m.set(row.path,JSON.stringify([row.mode,row.type,row.id]));}return m;};
 const before=tree(old),after=tree(next),blobSha1='31aa79387f27e730e33d871925e152e35e428031';if(after.get('LICENSE')!==JSON.stringify(['100644','blob',blobSha1]))throw Error('Reviewed seahash notice blob missing.');after.delete('LICENSE');if(before.size!==after.size||[...before].some(([k,v])=>after.get(k)!==v)||blob(files.LICENSE)!==blobSha1)throw Error('Reviewed seahash source differs beyond LICENSE.');
 return {files,releaseRevision:release,noticeRevision:notice,noticeSha256:pins.LICENSE,blobSha1,directory,sourceUrl:`https://gitlab.redox-os.org/api/v4/projects/redox-os%2Fseahash/repository/files/LICENSE/raw?ref=${notice}`};
}
