import {constants} from 'node:fs';
import {lstat, mkdir, open, rmdir, unlink} from 'node:fs/promises';
import {createHash} from 'node:crypto';
import path from 'node:path';
import {checkedFixturePath, StorageError} from './contracts.mjs';
import {IMPORT_LIMITS} from '../shared/conversation-import.mjs';

const fail = code => { throw new StorageError(code); };
const sameFile = (a,b) => (a.dev===b.dev || (process.platform==='win32' && (a.dev===0n || b.dev===0n))) && a.ino===b.ino && a.size===b.size &&
  a.nlink===1n && b.nlink===1n && a.mtimeNs===b.mtimeNs && a.ctimeNs===b.ctimeNs;

// Keep the selected export outside profile trees. The controller only opens a
// private, byte-verified copy, including when it checks for changes at commit.
async function selectedExport(file) {
  const lower = file.toLowerCase();
  for (const base of [process.env.APPDATA,process.env.LOCALAPPDATA].filter(Boolean)) {
    for (const name of ['MuseBench','musebench-desktop','local.musebench']) {
      const root=path.resolve(base,name).toLowerCase();
      if (lower===root || lower.startsWith(root+path.sep)) fail('PATH_UNSAFE');
    }
  }
  checkedFixturePath(file);
  for (let dir=path.dirname(file); ; dir=path.dirname(dir)) {
    for (const name of ['migration-fixture.json','.musebench-native-profile.json']) {
      try { await lstat(path.join(dir,name)); fail('PATH_UNSAFE'); }
      catch (error) { if (error.code!=='ENOENT') throw error; }
    }
    if (path.dirname(dir)===dir) break;
  }
  const before=await lstat(file,{bigint:true});
  if (!before.isFile() || before.size<1n || before.size>BigInt(IMPORT_LIMITS.decodedBytes)) fail('UNSUPPORTED');
  const handle=await open(file,constants.O_RDONLY|(constants.O_NOFOLLOW??0));
  try {
    if (!sameFile(before,await handle.stat({bigint:true}))) fail('CONFLICT');
    const bytes=Buffer.alloc(Number(before.size)+1);
    let used=0;
    while (used<bytes.length) {
      const {bytesRead}=await handle.read(bytes,used,bytes.length-used,used);
      if (!bytesRead) break;
      used+=bytesRead;
    }
    checkedFixturePath(file);
    if (used!==Number(before.size) || !sameFile(before,await handle.stat({bigint:true})) ||
        !sameFile(before,await lstat(file,{bigint:true}))) fail('CONFLICT');
    return bytes.subarray(0,used);
  } finally { await handle.close(); }
}

export async function importPortableConversations(controller, file, outer) {
  const bytes=await selectedExport(file);
  const digest=createHash('sha256').update(bytes).digest('hex');
  const dir=path.join(outer,'selected-export');
  await mkdir(dir);
  const copy=path.join(dir,path.basename(file));
  const writer=await open(copy,'wx');
  let preview;
  try {
    try { await writer.writeFile(bytes); } finally { await writer.close(); }
    preview=await controller.prepareConversationImport(copy);
    if (preview.sourceDigest!==digest) fail('CORRUPT');
    const ids=preview.conversations.map(row=>row.id);
    // The original importer enforces its aggregate limits and commits atomically.
    const result=await controller.conversationImport({type:'confirm',token:preview.token,ids});
    if (result.imported+result.skipped!==ids.length) fail('CORRUPT');
    return {
      exportSha256:digest, importedConversations:result.imported,
      duplicateConversations:result.skipped, emptyConversations:preview.skippedConversations,
      omittedMessagesInReadableConversations:preview.conversations.reduce((sum,row)=>sum+row.omittedMessages,0),
      omittedBlocksInReadableConversations:preview.conversations.reduce((sum,row)=>sum+row.omittedBlocks,0),
    };
  } finally {
    try {
      if (preview) await controller.conversationImport({type:'discard',token:preview.token});
    } finally {
      await unlink(checkedFixturePath(dir,path.basename(copy)));
      await rmdir(dir);
    }
  }
}
