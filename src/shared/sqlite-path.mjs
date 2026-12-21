import path from 'node:path';

/** SQLite argument spelling only. Authority and file identities keep their original paths.
 * Relative, special and non-normalized inputs retain their existing behavior.
 * This does not remove the pinned SQLite VFS byte-length ceiling. */
export function sqliteFilePath(file){
 if(process.platform!=='win32'||typeof file!=='string'||!path.win32.isAbsolute(file)||path.win32.resolve(file)!==file)return file;
 return path.toNamespacedPath(file);
}
