import {readFile} from 'node:fs/promises';
import path from 'node:path';
import {createHash} from 'node:crypto';

// This is a single publisher-reviewed exception, not a general later-revision rule.
const directory='docs/validation/rust-gpui/licenses/evidence/simd_helpers-0.1.0';
const release='ca1a2f84aa386d758e98f8a609d990263932fb85', notice='82040194cd05affb060bf94d6f19f82a771d07fb';
const pins={
 'LICENSE':'d69f24ad84ec2ade64c0b68bdb31b41170e997b158370342056918329cc9af1e',
 'release-tree.json':'fe5b840ac06a764a770fe88eacebeaaa7584e6db2a27a893df70bed55d03d26a',
 'notice-tree.json':'119ca344417eef5a93f13763a0fb71949ca8c5ce1f9ee6f6f30ab69f38833375',
 'notice-commit.json':'b42aa183250b24ddfdcfad5f63059d4542da918fe904782b1586b44e96bbf938',
 'notice-pr.json':'70dcd33746a1743f6f7095d51f6879b9b35d69b9b79783f1397a9f0b2b6d9f69'
};
const digest=b=>createHash('sha256').update(b).digest('hex');
const blob=b=>createHash('sha1').update(`blob ${b.length}\0`).update(b).digest('hex');
export async function reviewedSimdNotice(root,pkg,{noLink}={}) {
 if(pkg.name!=='simd_helpers'||pkg.version!=='0.1.0'||pkg.source!=='registry+https://github.com/rust-lang/crates.io-index'||pkg.checksum!=='95890f873bec569a0362c235787f3aca6e1e887302ba4840839bcc6459c42da6'||pkg.archiveSha256!==pkg.checksum||pkg.vcsRevision!==release||pkg.vcsPath!==''||pkg.repository!=='https://github.com/lu-zero/simd_helpers')throw Error('Unreviewed simd_helpers identity.');
 const files={};for(const [name,pin] of Object.entries(pins)){const file=path.join(root,directory,name);if(noLink)await noLink(file);const bytes=await readFile(file);if(digest(bytes)!==pin)throw Error('Reviewed simd_helpers evidence changed.');files[name]=bytes;}
 const old=JSON.parse(files['release-tree.json']),next=JSON.parse(files['notice-tree.json']),commit=JSON.parse(files['notice-commit.json']),pr=JSON.parse(files['notice-pr.json']);
 if(old.sha!==release||next.sha!==notice||old.truncated!==false||next.truncated!==false||!Array.isArray(old.tree)||!Array.isArray(next.tree)||commit.sha!==notice||commit.parents?.length!==1||commit.parents[0].sha!==release||commit.files?.length!==1||commit.files[0].filename!=='LICENSE'||commit.files[0].status!=='added'||!pr.merged||pr.merged_by?.login!=='lu-zero'||pr.merge_commit_sha!==notice)throw Error('Reviewed simd_helpers owner/commit evidence mismatch.');
 const tree=rows=>{const m=new Map();for(const row of rows){if(!row.path||m.has(row.path))throw Error('Duplicate source tree path.');m.set(row.path,JSON.stringify([row.mode,row.type,row.sha]));}return m;};
 const before=tree(old.tree),after=tree(next.tree);if(after.get('LICENSE')!==JSON.stringify(['100644','blob','1b7c6aaa5106ef1459ed8c539c06d640e0e0a784']))throw Error('Reviewed notice blob missing.');after.delete('LICENSE');if(before.size!==after.size||[...before].some(([k,v])=>after.get(k)!==v)||blob(files.LICENSE)!=='1b7c6aaa5106ef1459ed8c539c06d640e0e0a784')throw Error('Reviewed source tree differs beyond LICENSE.');
 return {files,noticeRevision:notice,releaseRevision:release,noticeSha256:pins.LICENSE,blobSha1:'1b7c6aaa5106ef1459ed8c539c06d640e0e0a784',directory};
}
