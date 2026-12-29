const original=new URL('../../src/shared/project-git.mjs',import.meta.url).href;
const replacement=new URL('./history-endpoint-project-git.mjs',import.meta.url).href;
export async function resolve(specifier,context,next){const found=await next(specifier,context);return found.url===original?{url:replacement,shortCircuit:true}:found;}
