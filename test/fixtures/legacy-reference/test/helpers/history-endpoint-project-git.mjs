// Fixture metadata only; the real pure repository parser remains available.
export {githubRepository,isPlainGitDirectory} from '../../src/shared/project-git.mjs?history-endpoint-pure';
export async function projectGit(){return{repositoryUrl:null,branch:null};}
